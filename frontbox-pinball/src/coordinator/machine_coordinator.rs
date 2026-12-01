use frontbox_core::prelude::*;
use frontbox_core::provided::SwitchCombo;
use frontbox_scene::{Completes, PlayableScene, SceneSystemExt};

use crate::ball_management::BallManagerExt;
use crate::*;

/// How long, after an activity ends, a game waits for balls still in play to come home
const BALL_RETURN_TIMEOUT: Duration = Duration::from_secs(30);
/// The scene played as the menu opens, unless `menu_opened_scene` gives another
pub const MENU_OPENED_SCENE: &str = "frontbox/moments/menu_opened.scene";
/// The scene played as an activity is chosen from the menu, unless `activity_chosen_scene` gives another
pub const ACTIVITY_CHOSEN_SCENE: &str = "frontbox/moments/activity_chosen.scene";
/// The scene played as the highlight moves to the next activity, unless `next_highlighted_scene` gives another
pub const NEXT_HIGHLIGHTED_SCENE: &str = "frontbox/moments/next_highlighted.scene";
/// The scene played as the highlight moves to the previous activity, unless `previous_highlighted_scene` gives
/// another
pub const PREVIOUS_HIGHLIGHTED_SCENE: &str = "frontbox/moments/previous_highlighted.scene";
/// The scene played as the menu closes with nothing chosen, unless `menu_closed_scene` gives another
pub const MENU_CLOSED_SCENE: &str = "frontbox/moments/menu_closed.scene";
/// How long the menu stays open with no button pressed
const MENU_TIMEOUT: Duration = Duration::from_secs(30);

/// Keeps track of what the machine is doing: which game type is selected, and which activity is running (a game, a
/// jukebox, an LED test). It publishes that as `MachineActivity`, and every other system decides from it when to be
/// active. It runs nothing itself.
///
/// Systems register the activities they run (`ctx.register_activity`), as they'd request a ball save: a game
/// manager its game types, anything else itself. They do it as they spawn, so the coordinator is added to the app
/// first. `default` names the game type selected at boot, and again each time an activity ends.
///
/// ```rust,ignore
/// app.system(MachineCoordinator::new("Standard"));
/// app.system(CompetitiveGame::new(4, player_systems, in_play_switches)); // registers "Standard"
/// app.system(JukeboxSystem::new()); // registers "Jukebox", in the player's menu
/// ```
///
/// - Selecting a game type (`select`, for a name the game manager says is one with `has_game_type`) makes the next
///   game that type. Nothing starts until a player is added.
/// - Adding a player (`add_player`, which `CreditsSystem` calls on a start press) starts a game of the selected type,
///   or joins the one running.
/// - Selecting any other activity (a jukebox, an LED test) runs it at once. It ends when its system says so
///   (`ctx.end_activity()`).
/// - A game is over when `GamePhase` goes back to `None`. If it left balls in play (a game quit during multiball), no
///   player can be added until they come home, or for 30 seconds at most.
///
/// ## The menu
/// The menu is how a player selects one of the activities registered to be in it (`Activity::in_player_menu`): game
/// types, and things for players such as a jukebox. It opens with nothing running (a button held, with
/// `menu_opens_when_held`, or `open_menu`), with the selected game type highlighted. `highlight_next` and `highlight_previous` move
/// through them, `choose` selects the highlighted one, and `close_menu` leaves things as they
/// were, as does 30 seconds with no button pressed. No player can be added while it's open.
///
/// The coordinator draws nothing: it publishes `ActivityMenu`, and another system shows it (`ActivityMenuSystem`, with
/// scenes that name the display). The buttons are the coordinator's, though: `menu_opens_when_held` names what
/// opens the menu, and `menu_switches` what works it while it's open.
///
/// ```rust,ignore
/// app.system(
///   MachineCoordinator::new("Standard")
///     .menu_opens_when_held(SwitchQ::name("action"), Duration::from_millis(1250))
///     .menu_opens_when_held(SwitchQ::name("left_flipper_button"), Duration::from_millis(2500))
///     .menu_switches(
///       SwitchQ::name("left_flipper_button"),
///       SwitchQ::name("right_flipper_button"),
///       SwitchQ::name("start"),
///     ),
/// );
/// app.system(ActivityMenuSystem::new().z(10));
/// ```
///
/// A scene plays as the menu opens, as the highlight moves, as an activity is chosen, and as the menu closes without
/// one. Those frontbox comes with each play a sound (`MENU_OPENED_SCENE`, `NEXT_HIGHLIGHTED_SCENE`,
/// `PREVIOUS_HIGHLIGHTED_SCENE`, `ACTIVITY_CHOSEN_SCENE`, `MENU_CLOSED_SCENE`), if the app has added them
/// (`frontbox_display::add_bundle`). The builder of the same name (`menu_opened_scene` and so on) gives another.
///
/// ## States
/// - `MachineActivity` - The selected game type, and the activity that's running, if one is.
/// - `ActivityMenu` - The activities registered to be in the menu, and the one highlighted while it's open.
/// - `PlayerEntry` - Open while a player can be added: nothing is running, the menu is closed and the balls are home,
///   or the running game says one can join.
///
/// ## Requires
/// - A `GameManager` and a `BallManager` at the root
pub struct MachineCoordinator {
  /// The game type selected at boot, and after each activity
  default: &'static str,
  /// What systems have registered, in the order they did
  activities: Vec<Registered>,
  selected: &'static str,
  running: Option<&'static str>,
  /// Set when an activity ends with balls from it still in play. Player entry stays closed until they come home, or
  /// this timer times out.
  ball_return_timer: Option<u64>,
  /// The activity highlighted in the menu, while it's open
  highlighted: Option<&'static str>,
  menu_switches: Option<MenuSwitches>,
  /// Each opens the menu when it completes
  menu_openers: Vec<SwitchCombo>,
  /// Closes the menu when no button has been pressed for a while
  menu_timer: Option<u64>,
  menu_opened_scene: Option<PlayableScene<Completes>>,
  activity_chosen_scene: Option<PlayableScene<Completes>>,
  next_highlighted_scene: Option<PlayableScene<Completes>>,
  previous_highlighted_scene: Option<PlayableScene<Completes>>,
  menu_closed_scene: Option<PlayableScene<Completes>>,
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
      highlighted: None,
      menu_switches: None,
      menu_openers: Vec::new(),
      menu_timer: None,
      menu_opened_scene: None,
      activity_chosen_scene: None,
      next_highlighted_scene: None,
      previous_highlighted_scene: None,
      menu_closed_scene: None,
      handle: SystemHandle::default(),
    }
  }

  /// Work the menu with these buttons while it's open: `previous` and `next` move the highlight (the flipper buttons,
  /// say), and `choose` selects the highlighted activity (the start button). They do nothing while it's closed, and
  /// something else opens it (`menu_opens_when_held`, or `open_menu`).
  pub fn menu_switches(mut self, previous: SwitchQ, next: SwitchQ, choose: SwitchQ) -> Self {
    self.menu_switches = Some(MenuSwitches {
      previous,
      next,
      choose,
    });
    self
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
  pub fn running(&self) -> Option<&'static str> {
    self.running
  }

  /// Open the menu when every switch in `switches` has been held for `duration`: one button, or several together.
  /// Call it again for another way to open it (the action button, or the left flipper button held for longer). The
  /// menu only opens with nothing running, so holding them during a game does nothing.
  pub fn menu_opens_when_held(mut self, switches: impl Into<SwitchQ>, duration: Duration) -> Self {
    self
      .menu_openers
      .push(SwitchCombo::new(switches).held_for(duration));
    self
  }

  /// A scene to play each time the menu opens, in place of the one frontbox comes with (`MENU_OPENED_SCENE`). It
  /// plays to its end, over whatever shows the menu.
  pub fn menu_opened_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.menu_opened_scene = Some(scene);
    self
  }

  /// A scene to play each time an activity is chosen from the menu, in place of the one frontbox comes with
  /// (`ACTIVITY_CHOSEN_SCENE`). It plays to its end, so it carries on into the activity that was chosen, or into
  /// attract mode after a game type was.
  pub fn activity_chosen_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.activity_chosen_scene = Some(scene);
    self
  }

  /// A scene to play each time the highlight moves to the next activity, in place of the one frontbox comes with
  /// (`NEXT_HIGHLIGHTED_SCENE`)
  pub fn next_highlighted_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.next_highlighted_scene = Some(scene);
    self
  }

  /// A scene to play each time the highlight moves to the previous activity, in place of the one frontbox comes with
  /// (`PREVIOUS_HIGHLIGHTED_SCENE`)
  pub fn previous_highlighted_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.previous_highlighted_scene = Some(scene);
    self
  }

  /// A scene to play each time the menu closes with nothing chosen (`close_menu`, or no button pressed for a while),
  /// in place of the one frontbox comes with (`MENU_CLOSED_SCENE`)
  pub fn menu_closed_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.menu_closed_scene = Some(scene);
    self
  }

  /// The activity highlighted in the menu. `None` while the menu is closed.
  pub fn highlighted(&self) -> Option<&'static str> {
    self.highlighted
  }

  /// Registers an activity that the system with id `owner` runs (`ctx.id()`), so it can be selected. It stays until
  /// that system is despawned. Does nothing if there's already one by that name.
  pub fn register_activity(&mut self, owner: u64, activity: Activity, ctx: &ServiceContext) {
    let name = activity.name;
    if self.find(name).is_some() {
      log::error!(target: "frontbox::coordinator", "An activity named {name} is already registered, ignored");
      return;
    }
    log::info!(target: "frontbox::coordinator", "{activity:?} registered by system {owner}");
    self.activities.push(Registered { owner, activity });
    self.publish(ctx);
  }

  /// Selects the activity named `name`. One of the game manager's game types (`GameManager::has_game_type`) becomes
  /// the one the next game is; any other activity runs at once. Does nothing while an activity is running, or if none
  /// by that name has been registered. Returns whether it was selected.
  pub fn select(&mut self, name: &str, ctx: &ServiceContext) -> bool {
    let Some(activity) = self.find(name) else {
      log::warn!(target: "frontbox::coordinator", "No activity named {name} has been registered, ignored");
      return false;
    };
    if let Some(running) = self.running {
      log::info!(target: "frontbox::coordinator", "{name} can't be selected while {running} is running, ignored");
      return false;
    }

    let name = activity.name;
    if is_game_type(name, &ctx.for_system(self.handle)) {
      log::info!(target: "frontbox::coordinator", "Game type {name} selected");
      self.selected = name;
    } else {
      log::info!(target: "frontbox::coordinator", "Running {name}");
      self.running = Some(name);
      // whatever was highlighted, the choice is made
      self.forget_menu(ctx);
    }
    self.publish(ctx);
    true
  }

  /// Opens the menu, with the selected game type highlighted. Does nothing while an activity is running, while the
  /// menu is already open, or with nothing registered to show in it. Returns whether it opened.
  pub fn open_menu(&mut self, ctx: &ServiceContext) -> bool {
    if let Some(running) = self.running {
      log::info!(target: "frontbox::coordinator", "The menu can't be opened while {running} is running, ignored");
      return false;
    }
    if self.highlighted.is_some() {
      return false;
    }
    let selected = self.menu_activities().find(|name| *name == self.selected);
    let Some(highlighted) = selected.or(self.menu_activities().next()) else {
      log::warn!(target: "frontbox::coordinator", "No activity has been registered to be in the menu, so it has nothing to show");
      return false;
    };
    log::info!(target: "frontbox::coordinator", "Menu opened");
    if let Some(scene) = &self.menu_opened_scene {
      ctx.for_system(self.handle).play_scene(scene);
    }
    self.highlighted = Some(highlighted);
    self.restart_menu_timeout(ctx);
    self.publish(ctx);
    true
  }

  /// Highlights the activity after the one highlighted now, going around to the first after the last. Does nothing
  /// while the menu is closed.
  pub fn highlight_next(&mut self, ctx: &ServiceContext) {
    if self.move_highlight(1, ctx) {
      play_moment(&self.next_highlighted_scene, &ctx.for_system(self.handle));
    }
  }

  /// Highlights the activity before the one highlighted now, going around to the last before the first. Does nothing
  /// while the menu is closed.
  pub fn highlight_previous(&mut self, ctx: &ServiceContext) {
    if self.move_highlight(-1, ctx) {
      play_moment(
        &self.previous_highlighted_scene,
        &ctx.for_system(self.handle),
      );
    }
  }

  /// Selects the highlighted activity (see `select`) and closes the menu. Does nothing while the menu is closed.
  /// Returns whether an activity was selected.
  pub fn choose(&mut self, ctx: &ServiceContext) -> bool {
    let Some(highlighted) = self.highlighted else {
      return false;
    };
    self.forget_menu(ctx);
    let selected = self.select(highlighted, ctx);
    if selected && let Some(scene) = &self.activity_chosen_scene {
      ctx.for_system(self.handle).play_scene(scene);
    }
    self.publish(ctx);
    selected
  }

  /// Closes the menu, leaving the selection as it was. Does nothing while it's closed.
  pub fn close_menu(&mut self, ctx: &ServiceContext) {
    if self.highlighted.is_none() {
      return;
    }
    log::info!(target: "frontbox::coordinator", "Menu closed");
    play_moment(&self.menu_closed_scene, &ctx.for_system(self.handle));
    self.forget_menu(ctx);
    self.publish(ctx);
  }

  /// Adds a player. With nothing running, a game of the selected type starts with them; otherwise they join the
  /// running game, if it lets them. Returns whether a player was added. `PlayerEntry` says whether one can be.
  pub fn add_player(&mut self, ctx: &ServiceContext) -> bool {
    let ctx = &ctx.for_system(self.handle);
    match self.running {
      Some(name) if is_game_type(name, ctx) => ctx
        .game_manager()
        .is_some_and(|mut game| game.add_player(ctx.into())),
      Some(name) => {
        log::info!(target: "frontbox::coordinator", "{name} is running, no player added");
        false
      }
      None if self.highlighted.is_some() => {
        log::info!(target: "frontbox::coordinator", "The menu is open, no player added");
        false
      }
      None if self.ball_return_timer.is_some() => {
        log::info!(target: "frontbox::coordinator", "Balls from the last game are still coming home, no player added");
        false
      }
      None => self.start_game(ctx),
    }
  }

  /// Ends the running activity, returning the machine to attract mode. `owner` is the id of the system that registered
  /// it (`ctx.id()`), as only it can. Does nothing if that isn't what's running. A game ends through its game manager
  /// instead, when `GamePhase` goes back to `None`.
  pub fn end_activity(&mut self, owner: u64, ctx: &ServiceContext) {
    let running = self.activities.iter().find(|registered| {
      registered.owner == owner && Some(registered.activity.name) == self.running
    });
    match running {
      Some(registered) if !is_game_type(registered.activity.name, &ctx.for_system(self.handle)) => {
        self.activity_ended(&ctx.for_system(self.handle))
      }
      _ => {
        log::warn!(target: "frontbox::coordinator", "System {owner} ended an activity it isn't running, ignored")
      }
    }
  }

  fn find(&self, name: &str) -> Option<Activity> {
    self.activities().find(|activity| activity.name == name)
  }

  /// The names of what the menu lists: the activities registered to be in it
  fn menu_activities(&self) -> impl Iterator<Item = &'static str> + '_ {
    self
      .activities()
      .filter(|activity| activity.in_player_menu)
      .map(|activity| activity.name)
  }

  /// Moves the highlight `by` places through the menu, going around at either end
  /// Returns whether the menu was open to move it in
  fn move_highlight(&mut self, by: isize, ctx: &ServiceContext) -> bool {
    let Some(highlighted) = self.highlighted else {
      return false;
    };
    let listed: Vec<&'static str> = self.menu_activities().collect();
    let Some(at) = listed.iter().position(|name| *name == highlighted) else {
      return false;
    };
    let to = (at as isize + by).rem_euclid(listed.len() as isize) as usize;
    self.highlighted = Some(listed[to]);
    self.restart_menu_timeout(ctx);
    self.publish(ctx);
    true
  }

  /// Counts `MENU_TIMEOUT` from now
  fn restart_menu_timeout(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    ctx.timers.cancel(self.menu_timer.take());
    self.menu_timer = Some(ctx.timers.start(MenuTimedOut, MENU_TIMEOUT.once()));
  }

  /// The menu is no longer open. The caller publishes.
  fn forget_menu(&mut self, ctx: &ServiceContext) {
    self.highlighted = None;
    ctx
      .for_system(self.handle)
      .timers
      .cancel(self.menu_timer.take());
  }

  fn on_switch(&mut self, switch: &Switch, ctx: &SystemContext) {
    if self.highlighted.is_none() {
      return;
    }
    let Some(switches) = &self.menu_switches else {
      return;
    };
    if switches.previous.matches(switch) {
      self.highlight_previous(ctx.into());
    } else if switches.next.matches(switch) {
      self.highlight_next(ctx.into());
    } else if switches.choose.matches(switch) {
      // When this is the start button, `CreditsSystem` hears the same press. It adds no player for it, as a state
      // set here takes effect in queue order: `PlayerEntry` is still closed for every system hearing this press.
      self.choose(ctx.into());
    }
  }

  fn start_game(&mut self, ctx: &SystemContext) -> bool {
    let name = self.selected;
    if self.find(name).is_none() || !is_game_type(name, ctx) {
      log::error!(target: "frontbox::coordinator", "No game type named {name} has been registered, so no game can start");
      return false;
    }
    log::info!(target: "frontbox::coordinator", "Starting a game of {name}");
    self.running = Some(name);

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
      .highlighted
      .is_some_and(|highlighted| self.find(highlighted).is_none())
    {
      self.forget_menu(ctx.into());
    }
    if self
      .running
      .is_some_and(|running| self.find(running).is_none())
    {
      self.activity_ended(ctx);
    } else {
      self.publish(ctx.into());
    }
  }

  /// The running activity is over
  fn activity_ended(&mut self, ctx: &SystemContext) {
    if let Some(running) = self.running.take() {
      log::info!(target: "frontbox::coordinator", "{running} ended");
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
      None => {
        self.highlighted.is_none()
          && self.ball_return_timer.is_none()
          && self.find(self.selected).is_some()
      }
      Some(name) if is_game_type(name, ctx) => {
        ctx.game_manager().is_some_and(|game| game.can_add_player())
      }
      Some(_) => false,
    }
  }

  /// Publishes `MachineActivity`, `ActivityMenu`, and `PlayerEntry` from `is_player_addable`. Called after anything that could change
  /// either; setting a state to the value it already has broadcasts nothing.
  fn publish(&self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    ctx.states.set(MachineActivity {
      selected: self.selected,
      running: self.running,
    });
    ctx.states.set(ActivityMenu {
      activities: self.menu_activities().collect(),
      highlighted: self.highlighted,
      descriptions: self
        .activities()
        .filter_map(|activity| Some((activity.name, activity.description?)))
        .collect(),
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
    Some("Keeps track of the selected game type, and which activity is running")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
    if self.menu_opened_scene.is_none() {
      self.menu_opened_scene = moment_scene::moment_scene(&ctx.resources, MENU_OPENED_SCENE);
    }
    if self.activity_chosen_scene.is_none() {
      self.activity_chosen_scene =
        moment_scene::moment_scene(&ctx.resources, ACTIVITY_CHOSEN_SCENE);
    }
    if self.next_highlighted_scene.is_none() {
      self.next_highlighted_scene =
        moment_scene::moment_scene(&ctx.resources, NEXT_HIGHLIGHTED_SCENE);
    }
    if self.previous_highlighted_scene.is_none() {
      self.previous_highlighted_scene =
        moment_scene::moment_scene(&ctx.resources, PREVIOUS_HIGHLIGHTED_SCENE);
    }
    if self.menu_closed_scene.is_none() {
      self.menu_closed_scene = moment_scene::moment_scene(&ctx.resources, MENU_CLOSED_SCENE);
    }
    self.publish(ctx.into());
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    // every opener hears every event, to keep track of its switches
    let mut held = false;
    for opener in &mut self.menu_openers {
      held |= opener.on_event(event, ctx);
    }
    if held {
      self.open_menu(ctx.into());
    }

    if let Some(SystemDespawned { id }) = event.downcast_ref::<SystemDespawned>() {
      self.forget(*id, ctx);
    } else if let Some(changed) = event.downcast_ref::<StateChanged<GamePhase>>() {
      if changed.to == GamePhase::None
        && self
          .running
          .is_some_and(|running| is_game_type(running, ctx))
      {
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
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      self.on_switch(switch, ctx);
    } else if event.is::<MenuTimedOut>() {
      log::info!(target: "frontbox::coordinator", "No button pressed for a while, closing the menu");
      self.menu_timer = None;
      self.close_menu(ctx.into());
    } else if event.is::<StateChanged<TurnPhase>>() || event.is::<PlayerAdded>() {
      // what the running game says about a player joining changes with these
      self.publish(ctx.into());
    }
  }
}

/// Whether the activity named `name` is one of the game manager's game types, which a player starts rather than
/// selecting it
fn is_game_type(name: &str, ctx: &SystemContext) -> bool {
  ctx
    .systems
    .get_dyn::<dyn GameManager>()
    .is_some_and(|game| game.has_game_type(name))
}

fn play_moment(scene: &Option<PlayableScene<Completes>>, ctx: &SystemContext) {
  if let Some(scene) = scene {
    ctx.play_scene(scene);
  }
}

/// An activity, and the system that runs it
struct Registered {
  owner: u64,
  activity: Activity,
}

/// The buttons that work the menu while it's open
struct MenuSwitches {
  previous: SwitchQ,
  next: SwitchQ,
  choose: SwitchQ,
}

// -- Signals --

#[derive(serde::Serialize, Event)]
struct MenuTimedOut;

#[derive(serde::Serialize, Event)]
struct BallReturnTimedOut;
