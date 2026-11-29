//! What the machine is doing, and what it does next.
//!
//! `MachineCoordinator` (at the root) is the one place that knows which game type is selected and whether a game or
//! something else (a jukebox, an LED test) is running. It runs none of them. Each activity is a system of its own, which
//! reads [`MachineActivity`] and decides for itself when to be active.
//!
//! # What the coordinator does
//! 1. **Keeps the registered activities.** A system registers what it runs as it spawns (`ctx.register_activity`):
//!    a game manager its game types, anything else itself. A registration lasts until that system is despawned. The
//!    coordinator is added to the app before the systems that register with it.
//! 2. **Keeps the selection.** One game type is selected: the default at boot and after anything ends, or another
//!    chosen with `select`. Selecting a game type starts nothing. Selecting anything else runs it at once.
//! 3. **Publishes [`MachineActivity`]**: the selected game type, and the activity that's running, if one is. With
//!    nothing running, the machine is in attract mode.
//! 4. **Starts games.** `ctx.add_player()` comes here. With nothing running, the selected game type is marked as
//!    running, the balls that are home are taken as all there are (`establish_ball_count`), and the player is passed
//!    to the game manager; otherwise they're passed to the running game.
//! 5. **Publishes `PlayerEntry`**, whether a player can be added: nothing is running and the balls are home, or the
//!    running game says one can join (`GameManager::can_add_player`). It's looked at again each time `GamePhase` or
//!    `TurnPhase` changes, or a player is added.
//! 6. **Waits for balls** after an activity ends with some still in play (a game quit during multiball). No player
//!    can be added until they come home, or for 30 seconds at most.
//! 7. **Runs the menu**, where a player selects a game type or entertainment. Utilities aren't in it: they're for
//!    the operator, and are run with `select`. It opens with nothing running, from a held button
//!    (`menu_opens_when_held`) or `ctx.open_activity_menu()`, and no player can be added while it's open. The
//!    coordinator moves the highlight and takes the choice, with the buttons named by `menu_switches`, and publishes
//!    [`ActivityMenu`]. It takes the buttons but draws nothing: a system for the machine's display shows the state
//!    (`DmdActivityMenuSystem` for a DMD).
//! 8. **Notices endings.** A game is over when `GamePhase` goes back to `None`. Anything else is over when its
//!    system says so (`ctx.end_activity()`), which only the system that registered it can do.
//!
//! # Who reads the state
//! - Attract mode (`AttractSystem`, `DmdAttractSystem`) stays off while anything runs.
//! - Entertainment or a utility is active while `MachineActivity::is_running` names it.
//! - A menu display (`DmdActivityMenuSystem`) reads [`ActivityMenu`].
//! - `CreditsSystem` reads `PlayerEntry`, and adds a player with `ctx.add_player()`.
//! - A game manager is started by the call in 4, and reads which of its game types is selected as the game starts:
//!   `CompetitiveGame` deals the players into the teams that game type names.
//!
//! ```rust,ignore
//! app.system(MachineCoordinator::new("Standard"));
//! app.system(
//!   CompetitiveGame::new(4, team_systems, in_play_switches)
//!     .game_types(["Standard".into(), GameType::new("Co-op").teams(1)]),
//! );
//! app.system(JukeboxSystem::new());
//!
//! impl System for JukeboxSystem {
//!   fn on_spawn(&mut self, ctx: &SystemContext) {
//!     ctx.register_activity(Activity::Entertainment("Jukebox"));
//!   }
//!
//!   fn is_active(&self, ctx: &SystemContext) -> bool {
//!     ctx.states.get::<MachineActivity>().is_running("Jukebox")
//!   }
//! }
//! ```

mod activity_ext;
mod machine_coordinator;

pub use activity_ext::*;
pub use machine_coordinator::*;

use std::collections::BTreeMap;

use frontbox_core::prelude::*;

/// What the machine is doing, set by `MachineCoordinator`. Read it with `ctx.states.get::<MachineActivity>()`, or
/// watch `StateChanged<MachineActivity>`.
///
/// Systems decide for themselves when to be active from it: attract mode while nothing is running, a jukebox while
/// it's what's running, a game manager for the game types that are its own.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MachineActivity {
  /// The game type the next game will be, or the one being played. Empty until one is registered.
  pub selected: &'static str,
  /// The activity that's running. `None` is attract mode.
  pub running: Option<Activity>,
}

impl MachineActivity {
  /// Whether the activity named `name` is running
  pub fn is_running(&self, name: &str) -> bool {
    self.running.is_some_and(|running| running.name() == name)
  }

  /// Whether something that isn't a game is running: entertainment, or a utility
  pub fn is_non_game(&self) -> bool {
    self.running.is_some() && !self.is_game()
  }

  /// Whether a game is running, of any type
  pub fn is_game(&self) -> bool {
    matches!(self.running, Some(Activity::Game(_)))
  }
}

/// The menu a player selects a game type or entertainment from, set by `MachineCoordinator`. Read it with
/// `ctx.states.get::<ActivityMenu>()`, or watch `StateChanged<ActivityMenu>`. It's the same whatever the machine shows
/// it on: a system for the machine's display reads it and draws it.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct ActivityMenu {
  /// The registered game types and entertainment, in the order they were registered. They're here while the menu is
  /// closed too. Utilities aren't among them.
  pub activities: Vec<Activity>,
  /// The activity that `choose` would select. `None` while the menu is closed.
  pub highlighted: Option<Activity>,
  /// A line about each activity registered with one, by its name, for the menu to show under it
  pub descriptions: BTreeMap<&'static str, &'static str>,
}

impl ActivityMenu {
  /// The line about `activity` it was registered with, if any
  pub fn description(&self, activity: Activity) -> Option<&'static str> {
    self.descriptions.get(activity.name()).copied()
  }

  pub fn is_open(&self) -> bool {
    self.highlighted.is_some()
  }

  /// Where the highlighted activity is in `activities`, from 0
  pub fn highlighted_index(&self) -> Option<usize> {
    let highlighted = self.highlighted?;
    self
      .activities
      .iter()
      .position(|activity| *activity == highlighted)
  }
}

/// Something the machine can do, one at a time, by its name
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  /// A game type: standard, teams, tournament. Players are added to it, for a credit unless on free play.
  Game(&'static str),
  /// Something for a player that isn't a game: a jukebox. It's in the player's menu, and runs as soon as it's selected.
  Entertainment(&'static str),
  /// Something for the operator: an LED test. It isn't in the player's menu, and runs as soon as it's selected.
  Utility(&'static str),
}

impl Activity {
  /// Whether a player can choose it from the menu: a game type or entertainment
  pub fn is_in_player_menu(&self) -> bool {
    !matches!(self, Activity::Utility(_))
  }

  pub fn name(&self) -> &'static str {
    match self {
      Activity::Game(name) | Activity::Entertainment(name) | Activity::Utility(name) => name,
    }
  }
}
