use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_core::provided::SwitchCombo;
use frontbox_scene::{Completes, PlayableScene, SceneSystemExt};

use crate::ball_management::BallManagerExt;
use crate::*;

/// How long, after a program ends, a game waits for balls still in play to come home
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

/// Keeps the game type the next game is, starts games, and runs the menu a player picks a game type or another
/// activity from. What the machine is doing is the [`MachineProgram`] slot, which the game manager and other programs
/// hold while they run: `GameSelectSystem` reads it, and holds it never.
///
/// ```rust,ignore
/// app.system(GameSelectSystem::new("Standard"));
/// app.system(CompetitiveGame::new(4, player_systems, in_play_switches)); // its game types are "Standard" and more
/// ```
///
/// - Selecting a game type (`select_game_type`, or from the menu) makes the next game that type. Nothing starts until
///   a player is added. The game types are the game manager's (`GameManager::game_types`), and `default` names the
///   one selected at boot, and again each time a program ends.
/// - Adding a player (`add_player`, which `CreditsSystem` calls on a start press) starts a game of the selected type,
///   or joins the one running. The game manager holds the slot for the game.
/// - When the slot is let go of, the game or other program is over. If it left balls in play (a game quit during
///   multiball), no player can be added until they come home, or for 30 seconds at most.
///
/// ## The menu
/// The menu is how a player picks a game type, or something else the app lists for them with `menu_activity`, such
/// as a jukebox. Something for the operator, such as a coil test, isn't listed. It opens while nothing holds the slot
/// (a button held, with `menu_opens_when_held`, or `open_menu`), with the selected game type highlighted.
/// `highlight_next` and `highlight_previous` move through them, `choose` picks the highlighted one, and `close_menu`
/// leaves things as they were, as does 30 seconds with no button pressed. No player can be added while it's open.
///
/// `GameSelectSystem` draws nothing: it publishes `ActivityMenu`, and another system shows it (`ActivityMenuSystem`, with
/// scenes that name the display). The buttons are `GameSelectSystem`'s, though: `menu_opens_when_held` names what
/// opens the menu, and `menu_switches` what works it while it's open.
///
/// ```rust,ignore
/// app.system(
///   GameSelectSystem::new("Standard")
///     .menu_activity(
///       MenuActivity::new("Jukebox", |ctx| ctx.systems.with::<Jukebox, _>(|jukebox| jukebox.start(ctx.into())).unwrap_or(false))
///         .description("Play any track"),
///     )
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
/// - `SelectedGameType` - The game type the next game will be, or the one being played.
/// - `ActivityMenu` - What's in the menu, and the one highlighted while it's open.
/// - `PlayerEntry` - Open while a player can be added: nothing holds the slot, the menu is closed and the balls are
///   home, or the running game says one can join.
///
/// ## Requires
/// - A `GameManager` and a `BallManager` at the root
pub struct GameSelectSystem {
  /// The game type selected at boot, and after each program
  default: &'static str,
  selected: &'static str,
  /// What the app listed for the menu, after the game types
  menu_activities: Vec<MenuActivity>,
  /// Set when a program ends with balls from it still in play. Player entry stays closed until they come home, or
  /// this timer times out.
  ball_return_timer: Option<u64>,
  /// What's highlighted in the menu, by name, while it's open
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

impl GameSelectSystem {
  /// `default` is the name of the game type selected at boot, and again after each program
  pub fn new(default: &'static str) -> Self {
    Self {
      default,
      selected: default,
      menu_activities: Vec::new(),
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

  /// Lists `activity` in the menu, after the game types and anything listed before it
  pub fn menu_activity(mut self, activity: MenuActivity) -> Self {
    self.menu_activities.push(activity);
    self
  }

  /// Work the menu with these buttons while it's open: `previous` and `next` move the highlight (the flipper buttons,
  /// say), and `choose` picks the highlighted one (the start button). They do nothing while it's closed, and
  /// something else opens it (`menu_opens_when_held`, or `open_menu`).
  pub fn menu_switches(mut self, previous: SwitchQ, next: SwitchQ, choose: SwitchQ) -> Self {
    self.menu_switches = Some(MenuSwitches {
      previous,
      next,
      choose,
    });
    self
  }

  /// Open the menu when every switch in `switches` has been held for `duration`: one button, or several together.
  /// Call it again for another way to open it (the action button, or the left flipper button held for longer). The
  /// menu only opens while nothing holds the slot, so holding them during a game does nothing.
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

  /// The game type the next game will be, or the one being played
  pub fn selected(&self) -> &'static str {
    self.selected
  }

  /// What's highlighted in the menu, by name. `None` while the menu is closed.
  pub fn highlighted(&self) -> Option<&'static str> {
    self.highlighted
  }

  /// Makes the game type named `name` the one the next game is. Does nothing while the machine is doing something
  /// (the slot is held), or if the game manager has no game type by that name. Returns whether it was selected.
  pub fn select_game_type(&mut self, name: &str, ctx: &ServiceContext) -> bool {
    let ctx = &ctx.for_system(self.handle);
    if let Some(holder) = ctx.slots.holder::<MachineProgram>() {
      log::info!(target: "frontbox::game_select", "{name} can't be selected while {} is running, ignored", holder.name);
      return false;
    }
    let Some(name) = game_types(ctx)
      .into_iter()
      .map(|(name, _)| name)
      .find(|game_type| *game_type == name)
    else {
      log::warn!(target: "frontbox::game_select", "The game manager has no game type named {name}, ignored");
      return false;
    };
    log::info!(target: "frontbox::game_select", "Game type {name} selected");
    self.selected = name;
    self.publish(ctx.into());
    true
  }

  /// Opens the menu, with the selected game type highlighted. Does nothing while the machine is doing something (the
  /// slot is held), while the menu is already open, or with nothing to show in it. Returns whether it opened.
  pub fn open_menu(&mut self, ctx: &ServiceContext) -> bool {
    let ctx = &ctx.for_system(self.handle);
    if let Some(holder) = ctx.slots.holder::<MachineProgram>() {
      log::info!(target: "frontbox::game_select", "The menu can't be opened while {} is running, ignored", holder.name);
      return false;
    }
    if self.highlighted.is_some() {
      return false;
    }
    let listed = self.menu_names(ctx);
    let selected = listed.iter().find(|name| **name == self.selected);
    let Some(highlighted) = selected.or(listed.first()).copied() else {
      log::warn!(target: "frontbox::game_select", "The menu has nothing to show: no game types, and no activities listed");
      return false;
    };
    log::info!(target: "frontbox::game_select", "Menu opened");
    play_moment(&self.menu_opened_scene, ctx);
    self.highlighted = Some(highlighted);
    self.restart_menu_timeout(ctx.into());
    self.publish(ctx.into());
    true
  }

  /// Highlights the one after the one highlighted now, going around to the first after the last. Does nothing while
  /// the menu is closed.
  pub fn highlight_next(&mut self, ctx: &ServiceContext) {
    if self.move_highlight(1, ctx) {
      play_moment(&self.next_highlighted_scene, &ctx.for_system(self.handle));
    }
  }

  /// Highlights the one before the one highlighted now, going around to the last before the first. Does nothing while
  /// the menu is closed.
  pub fn highlight_previous(&mut self, ctx: &ServiceContext) {
    if self.move_highlight(-1, ctx) {
      play_moment(
        &self.previous_highlighted_scene,
        &ctx.for_system(self.handle),
      );
    }
  }

  /// Picks the highlighted one and closes the menu: a game type is selected (see `select_game_type`), and anything
  /// else is started. Does nothing while the menu is closed. Returns whether a game type was selected or an activity
  /// started.
  pub fn choose(&mut self, ctx: &ServiceContext) -> bool {
    let Some(highlighted) = self.highlighted else {
      return false;
    };
    self.forget_menu(ctx);
    let chosen = match self.menu_activity_named(highlighted) {
      Some(start) => {
        let started = start(&ctx.for_system(self.handle));
        match started {
          true => log::info!(target: "frontbox::game_select", "{highlighted} chosen from the menu"),
          false => {
            log::info!(target: "frontbox::game_select", "{highlighted} was chosen from the menu, but didn't start")
          }
        }
        started
      }
      None => self.select_game_type(highlighted, ctx),
    };
    if chosen {
      play_moment(&self.activity_chosen_scene, &ctx.for_system(self.handle));
    }
    self.publish(ctx);
    chosen
  }

  /// Closes the menu, leaving the selection as it was. Does nothing while it's closed.
  pub fn close_menu(&mut self, ctx: &ServiceContext) {
    if self.highlighted.is_none() {
      return;
    }
    log::info!(target: "frontbox::game_select", "Menu closed");
    play_moment(&self.menu_closed_scene, &ctx.for_system(self.handle));
    self.forget_menu(ctx);
    self.publish(ctx);
  }

  /// Adds a player. With nothing holding the slot, a game of the selected type starts with them; during a game, they
  /// join it, if it lets them. Returns whether a player was added. `PlayerEntry` says whether one can be.
  pub fn add_player(&mut self, ctx: &ServiceContext) -> bool {
    let ctx = &ctx.for_system(self.handle);
    match ctx.slots.holder::<MachineProgram>() {
      Some(_) if is_game_in_progress(ctx) => ctx
        .game_manager()
        .is_some_and(|mut game| game.add_player(ctx.into())),
      Some(holder) => {
        log::info!(target: "frontbox::game_select", "{} is running, no player added", holder.name);
        false
      }
      None if self.highlighted.is_some() => {
        log::info!(target: "frontbox::game_select", "The menu is open, no player added");
        false
      }
      None if self.ball_return_timer.is_some() => {
        log::info!(target: "frontbox::game_select", "Balls from the last game are still coming home, no player added");
        false
      }
      None => self.start_game(ctx),
    }
  }

  /// The start of the one named `name` the app listed for the menu, if it's one of those rather than a game type
  fn menu_activity_named(&self, name: &str) -> Option<Arc<StartActivity>> {
    self
      .menu_activities
      .iter()
      .find(|activity| activity.name == name)
      .map(|activity| activity.start.clone())
  }

  /// The names of what the menu lists: the game types, then what the app listed
  fn menu_names(&self, ctx: &SystemContext) -> Vec<&'static str> {
    game_types(ctx)
      .into_iter()
      .map(|(name, _)| name)
      .chain(self.menu_activities.iter().map(|activity| activity.name))
      .collect()
  }

  /// Moves the highlight `by` places through the menu, going around at either end
  /// Returns whether the menu was open to move it in
  fn move_highlight(&mut self, by: isize, ctx: &ServiceContext) -> bool {
    let Some(highlighted) = self.highlighted else {
      return false;
    };
    let listed = self.menu_names(&ctx.for_system(self.handle));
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
    if !game_types(ctx)
      .iter()
      .any(|(game_type, _)| *game_type == name)
    {
      log::error!(target: "frontbox::game_select", "The game manager has no game type named {name}, so no game can start");
      return false;
    }
    log::info!(target: "frontbox::game_select", "Starting a game of {name}");

    // A game starts assuming the balls that are home are all there are, so one that a ball search gave up on in the
    // last game isn't waited for in this one
    ctx.establish_ball_count();

    let added = ctx
      .game_manager()
      .is_some_and(|mut game| game.add_player(ctx.into()));
    if !added {
      log::warn!(target: "frontbox::game_select", "The game manager didn't take the first player, no game started");
    }
    self.publish(ctx.into());
    added
  }

  /// The slot was let go of: the game or other program is over
  fn program_ended(&mut self, ctx: &SystemContext) {
    self.selected = self.default;

    // A game started now would count too few balls, so one can't start until these come home
    let in_play = ctx.balls_in_play();
    if in_play > 0 && self.ball_return_timer.is_none() {
      log::info!(target: "frontbox::game_select", "Waiting for {} ball(s) to come home before a game can start", in_play);
      self.ball_return_timer = Some(
        ctx
          .timers
          .start(BallReturnTimedOut, BALL_RETURN_TIMEOUT.once()),
      );
    }
    self.publish(ctx.into());
  }

  /// The balls from the last program came home, or stopped being waited for
  fn balls_returned(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.ball_return_timer.take());
    self.publish(ctx.into());
  }

  fn is_player_addable(&self, ctx: &SystemContext) -> bool {
    match ctx.slots.holder::<MachineProgram>() {
      None => {
        self.highlighted.is_none()
          && self.ball_return_timer.is_none()
          && game_types(ctx)
            .iter()
            .any(|(name, _)| *name == self.selected)
      }
      Some(_) if is_game_in_progress(ctx) => {
        ctx.game_manager().is_some_and(|game| game.can_add_player())
      }
      Some(_) => false,
    }
  }

  /// Publishes `SelectedGameType`, `ActivityMenu`, and `PlayerEntry` from `is_player_addable`. Called after anything
  /// that could change them; setting a state to the value it already has broadcasts nothing.
  fn publish(&self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    let game_types = game_types(ctx);
    ctx.states.set(SelectedGameType(self.selected));
    ctx.states.set(ActivityMenu {
      activities: self.menu_names(ctx),
      highlighted: self.highlighted,
      descriptions: game_types
        .into_iter()
        .chain(
          self
            .menu_activities
            .iter()
            .map(|activity| (activity.name, activity.description)),
        )
        .filter_map(|(name, description)| Some((name, description?)))
        .collect(),
    });
    ctx.states.set(if self.is_player_addable(ctx) {
      PlayerEntry::Open
    } else {
      PlayerEntry::Closed
    });
  }
}

impl System for GameSelectSystem {
  fn description() -> Option<&'static str> {
    Some("Keeps the selected game type, starts games, and runs the menu a player picks a game from")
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

    if let Some(changed) = event.downcast_ref::<SlotChanged<MachineProgram>>() {
      if changed.to.is_none() {
        self.program_ended(ctx);
      } else {
        // the machine is doing something else now, whatever was highlighted
        self.forget_menu(ctx.into());
        self.publish(ctx.into());
      }
    } else if self.ball_return_timer.is_some() && is_last_ball_gone(event) {
      self.balls_returned(ctx);
    } else if event.is::<BallReturnTimedOut>() {
      // they're left out of the next game's count (see `establish_ball_count`)
      log::warn!(target: "frontbox::game_select", "Balls from the last game didn't come home, no longer waiting for them");
      self.ball_return_timer = None;
      self.balls_returned(ctx);
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      self.on_switch(switch, ctx);
    } else if event.is::<MenuTimedOut>() {
      log::info!(target: "frontbox::game_select", "No button pressed for a while, closing the menu");
      self.menu_timer = None;
      self.close_menu(ctx.into());
    } else if event.is::<StateChanged<GamePhase>>()
      || event.is::<StateChanged<TurnPhase>>()
      || event.is::<PlayerAdded>()
      || event.is::<SystemSpawned>()
      || event.is::<SystemDespawned>()
    {
      // what the running game says about a player joining changes with these, and the game types come and go with
      // the game manager
      self.publish(ctx.into());
    }
  }
}

/// Something other than a game type that the menu lists for a player to pick, such as a jukebox. Picking it calls
/// `start`, which asks the system to start, most often through a public method that claims the [`MachineProgram`] slot
/// for it, and returns whether it did.
///
/// ```rust,ignore
/// MenuActivity::new("Jukebox", |ctx| ctx.systems.with::<Jukebox, _>(|jukebox| jukebox.start(ctx.into())).unwrap_or(false))
///   .description("Play any track")
/// ```
pub struct MenuActivity {
  name: &'static str,
  description: Option<&'static str>,
  start: Arc<StartActivity>,
}

impl MenuActivity {
  /// Listed as `name`, starting with `start`
  pub fn new(name: &'static str, start: impl Fn(&SystemContext) -> bool + 'static) -> Self {
    Self {
      name,
      description: None,
      start: Arc::new(start),
    }
  }

  /// A line about it for the menu to show under its name, such as "Play any track"
  pub fn description(mut self, description: &'static str) -> Self {
    self.description = Some(description);
    self
  }
}

/// Asks a system to start, returning whether it did
type StartActivity = dyn Fn(&SystemContext) -> bool;

/// The game manager's game types, by name and the line about each, if any. None without a game manager.
fn game_types(ctx: &SystemContext) -> Vec<(&'static str, Option<&'static str>)> {
  ctx
    .game_manager()
    .map(|game| {
      game
        .game_types()
        .iter()
        .map(|game_type| (game_type.name, game_type.description))
        .collect()
    })
    .unwrap_or_default()
}

/// A game holds the slot. Not while it's paused, as something else holds it then.
fn is_game_in_progress(ctx: &SystemContext) -> bool {
  ctx.states.is_any(&[
    GamePhase::Starting,
    GamePhase::Active,
    GamePhase::Ending,
  ])
}

fn play_moment(scene: &Option<PlayableScene<Completes>>, ctx: &SystemContext) {
  if let Some(scene) = scene {
    ctx.play_scene(scene);
  }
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
