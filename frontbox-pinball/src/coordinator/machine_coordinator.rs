use frontbox_core::prelude::*;

use crate::ball_management::BallManagerExt;
use crate::*;

/// How long, after an activity ends, a game waits for balls still in play to come home
const BALL_RETURN_TIMEOUT: Duration = Duration::from_secs(30);

/// Keeps track of what the machine is doing: which game type is selected, and whether a game or a utility (a
/// jukebox, an LED test) is running. It publishes that as `MachineActivity`, and every other system decides from it
/// when to be active. It runs nothing itself.
///
/// Systems register the activities they run (`ctx.register_activity`), as they'd request a ball save: a game
/// manager its game types, a utility itself. They do it as they spawn, so the coordinator is added to the app first. `default` names the game type selected at boot, and again each time an activity ends.
///
/// ```rust,ignore
/// app.system(MachineCoordinator::new("Standard"));
/// app.system(CompetitiveGame::new(4, player_systems, in_play_switches)); // registers "Standard"
/// app.system(JukeboxSystem::new()); // registers a utility
/// ```
///
/// - Selecting a game type (`select`) makes the next game that type. Nothing starts until a player is added.
/// - Adding a player (`add_player`, which `CreditsSystem` calls on a start press) starts a game of the selected type,
///   or joins the one running.
/// - Selecting a utility runs it at once. It ends when its system says so (`ctx.end_utility()`).
/// - A game is over when `GamePhase` goes back to `None`. If it left balls in play (a game quit during multiball), no
///   player can be added until they come home, or for 30 seconds at most.
///
/// ## States
/// - `MachineActivity` - The selected game type, and the activity that's running, if one is.
/// - `PlayerEntry` - Open while a player can be added: nothing is running and the balls are home, or the running
///   game says one can join.
///
/// ## Requires
/// - A `GameManager` and a `BallManager` at the root
pub struct MachineCoordinator {
  /// The game type selected at boot, and after each activity
  default: &'static str,
  /// What systems have registered, in the order they did
  activities: Vec<Registered>,
  selected: &'static str,
  running: Option<Activity>,
  /// Set when an activity ends with balls from it still in play. Player entry stays closed until they come home, or
  /// this timer times out.
  ball_return_timer: Option<u64>,
  handle: SystemHandle,
}

impl MachineCoordinator {
  /// `default` is the name of the game type selected at boot, and again after each activity
  pub fn new(default: &'static str) -> Self {
    Self {
      default,
      activities: Vec::new(),
      selected: default,
      running: None,
      ball_return_timer: None,
      handle: SystemHandle::default(),
    }
  }

  /// Every activity registered so far, in the order they were
  pub fn activities(&self) -> impl Iterator<Item = Activity> + '_ {
    self.activities.iter().map(|registered| registered.activity)
  }

  /// The game type the next game will be, or the one being played
  pub fn selected(&self) -> &'static str {
    self.selected
  }

  /// The activity that's running, if one is
  pub fn running(&self) -> Option<Activity> {
    self.running
  }

  /// Registers an activity that the system with id `owner` runs (`ctx.id()`), so it can be selected. It stays until
  /// that system is despawned. Does nothing if there's already one by that name.
  pub fn register_activity(&mut self, owner: u64, activity: Activity, ctx: &ServiceContext) {
    let name = activity.name();
    if self.find(name).is_some() {
      log::error!(target: "frontbox::coordinator", "An activity named {name} is already registered, ignored");
      return;
    }
    log::info!(target: "frontbox::coordinator", "{activity:?} registered by system {owner}");
    self.activities.push(Registered { owner, activity });
    self.publish(ctx);
  }

  /// Selects the activity named `name`. A game type becomes the one the next game is; a utility runs at once. Does
  /// nothing while an activity is running, or if none by that name has been registered. Returns whether it was
  /// selected.
  pub fn select(&mut self, name: &str, ctx: &ServiceContext) -> bool {
    let Some(activity) = self.find(name) else {
      log::warn!(target: "frontbox::coordinator", "No activity named {name} has been registered, ignored");
      return false;
    };
    if let Some(running) = self.running {
      log::info!(target: "frontbox::coordinator", "{name} can't be selected while {} is running, ignored", running.name());
      return false;
    }

    match activity {
      Activity::Game(name) => {
        log::info!(target: "frontbox::coordinator", "Game type {name} selected");
        self.selected = name;
      }
      Activity::Utility(name) => {
        log::info!(target: "frontbox::coordinator", "Running {name}");
        self.running = Some(activity);
      }
    }
    self.publish(ctx);
    true
  }

  /// Adds a player. With nothing running, a game of the selected type starts with them; otherwise they join the
  /// running game, if it lets them. Returns whether a player was added. `PlayerEntry` says whether one can be.
  pub fn add_player(&mut self, ctx: &ServiceContext) -> bool {
    let ctx = &ctx.for_system(self.handle);
    match self.running {
      Some(Activity::Utility(name)) => {
        log::info!(target: "frontbox::coordinator", "{name} is running, no player added");
        false
      }
      Some(Activity::Game(_)) => ctx
        .game_manager()
        .is_some_and(|mut game| game.add_player(ctx.into())),
      None if self.ball_return_timer.is_some() => {
        log::info!(target: "frontbox::coordinator", "Balls from the last game are still coming home, no player added");
        false
      }
      None => self.start_game(ctx),
    }
  }

  /// Ends the running utility, returning the machine to attract mode. `owner` is the id of the system that registered
  /// it (`ctx.id()`), as only it can. Does nothing if that isn't the utility running.
  pub fn end_utility(&mut self, owner: u64, ctx: &ServiceContext) {
    let running = self
      .activities
      .iter()
      .find(|registered| registered.owner == owner && Some(registered.activity) == self.running);
    match running {
      Some(Registered {
        activity: Activity::Utility(_),
        ..
      }) => self.activity_ended(&ctx.for_system(self.handle)),
      _ => {
        log::warn!(target: "frontbox::coordinator", "System {owner} ended a utility it isn't running, ignored")
      }
    }
  }

  fn find(&self, name: &str) -> Option<Activity> {
    self.activities().find(|activity| activity.name() == name)
  }

  fn start_game(&mut self, ctx: &SystemContext) -> bool {
    let Some(Activity::Game(name)) = self.find(self.selected) else {
      log::error!(target: "frontbox::coordinator", "No game type named {} has been registered, so no game can start", self.selected);
      return false;
    };
    log::info!(target: "frontbox::coordinator", "Starting a game of {name}");
    self.running = Some(Activity::Game(name));

    // A game starts assuming the balls that are home are all there are, so one that a ball search gave up on in the
    // last game isn't waited for in this one
    ctx.establish_ball_count();

    let added = ctx
      .game_manager()
      .is_some_and(|mut game| game.add_player(ctx.into()));
    if !added {
      log::warn!(target: "frontbox::coordinator", "The game manager didn't take the first player, no game started");
      self.running = None;
    }
    self.publish(ctx.into());
    added
  }

  /// A system was despawned: whatever it registered can't run any more
  fn forget(&mut self, owner: u64, ctx: &SystemContext) {
    let before = self.activities.len();
    self
      .activities
      .retain(|registered| registered.owner != owner);
    if self.activities.len() == before {
      return;
    }
    if self.find(self.selected).is_none() {
      self.selected = self.default;
    }
    if self
      .running
      .is_some_and(|running| self.find(running.name()).is_none())
    {
      self.activity_ended(ctx);
    } else {
      self.publish(ctx.into());
    }
  }

  /// The running game or utility is over
  fn activity_ended(&mut self, ctx: &SystemContext) {
    if let Some(running) = self.running.take() {
      log::info!(target: "frontbox::coordinator", "{} ended", running.name());
    }
    self.selected = self.default;

    // A game started now would count too few balls, so one can't start until these come home
    let in_play = ctx.balls_in_play();
    if in_play > 0 && self.ball_return_timer.is_none() {
      log::info!(target: "frontbox::coordinator", "Waiting for {} ball(s) to come home before a game can start", in_play);
      self.ball_return_timer = Some(
        ctx
          .timers
          .start(BallReturnTimedOut, BALL_RETURN_TIMEOUT.once()),
      );
    }
    self.publish(ctx.into());
  }

  /// The balls from the last activity came home, or stopped being waited for
  fn balls_returned(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.ball_return_timer.take());
    self.publish(ctx.into());
  }

  fn is_player_addable(&self, ctx: &SystemContext) -> bool {
    match self.running {
      None => self.ball_return_timer.is_none() && self.find(self.selected).is_some(),
      Some(Activity::Utility(_)) => false,
      Some(Activity::Game(_)) => ctx.game_manager().is_some_and(|game| game.can_add_player()),
    }
  }

  /// Publishes `MachineActivity`, and `PlayerEntry` from `is_player_addable`. Called after anything that could change
  /// either; setting a state to the value it already has broadcasts nothing.
  fn publish(&self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    ctx.states.set(MachineActivity {
      selected: self.selected,
      running: self.running,
    });
    ctx.states.set(if self.is_player_addable(ctx) {
      PlayerEntry::Open
    } else {
      PlayerEntry::Closed
    });
  }
}

impl System for MachineCoordinator {
  fn description() -> Option<&'static str> {
    Some("Keeps track of the selected game type, and whether a game or a utility is running")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
    self.publish(ctx.into());
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(SystemDespawned { id }) = event.downcast_ref::<SystemDespawned>() {
      self.forget(*id, ctx);
    } else if let Some(changed) = event.downcast_ref::<StateChanged<GamePhase>>() {
      if changed.to == GamePhase::None && matches!(self.running, Some(Activity::Game(_))) {
        self.activity_ended(ctx);
      } else {
        self.publish(ctx.into());
      }
    } else if self.ball_return_timer.is_some() && is_last_ball_gone(event) {
      self.balls_returned(ctx);
    } else if event.is::<BallReturnTimedOut>() {
      // they're left out of the next game's count (see `establish_ball_count`)
      log::warn!(target: "frontbox::coordinator", "Balls from the last game didn't come home, no longer waiting for them");
      self.ball_return_timer = None;
      self.balls_returned(ctx);
    } else if event.is::<StateChanged<TurnPhase>>() || event.is::<PlayerAdded>() {
      // what the running game says about a player joining changes with these
      self.publish(ctx.into());
    }
  }
}

/// An activity, and the system that runs it
struct Registered {
  owner: u64,
  activity: Activity,
}

// -- Signals --

#[derive(serde::Serialize, Event)]
struct BallReturnTimedOut;
