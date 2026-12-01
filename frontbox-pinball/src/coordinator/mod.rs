//! What the machine is doing, and what it does next.
//!
//! `MachineCoordinator` (at the root) is the one place that knows which game type is selected and which activity is
//! running: a game, a jukebox, an LED test. It runs none of them. Each activity is a system of its own, which reads
//! [`MachineActivity`] and decides for itself when to be active.
//!
//! # What the coordinator does
//! 1. **Keeps the registered activities.** A system registers what it runs as it spawns (`ctx.register_activity`):
//!    a game manager its game types, anything else itself. A registration lasts until that system is despawned. The
//!    coordinator is added to the app before the systems that register with it.
//! 2. **Keeps the selection.** One game type is selected: the default at boot and after anything ends, or another
//!    chosen with `select`. The game manager says which activities are its game types
//!    (`GameManager::has_game_type`). Selecting one starts nothing. Selecting any other activity runs it at once.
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
//! 7. **Runs the menu**, where a player selects one of the activities registered to be in it
//!    ([`Activity::in_player_menu`]): game types, and things for players such as a jukebox. Anything else, such as an
//!    LED test for the operator, is run with `select`. It opens with nothing running, from a held button
//!    (`menu_opens_when_held`) or `ctx.open_activity_menu()`, and no player can be added while it's open. The
//!    coordinator moves the highlight and takes the choice, with the buttons named by `menu_switches`, and publishes
//!    [`ActivityMenu`]. It takes the buttons but draws nothing: another system shows the state (`ActivityMenuSystem`).
//! 8. **Notices endings.** A game is over when `GamePhase` goes back to `None`. Any other activity is over when its
//!    system says so (`ctx.end_activity()`), which only the system that registered it can do.
//!
//! # Who reads the state
//! - Attract mode (`AttractSystem`) stays off while anything runs.
//! - An activity's system is active while `MachineActivity::is_running` names it.
//! - The menu's scenes (`ActivityMenuSystem`) read [`ActivityMenu`].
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
//!     ctx.register_activity(Activity::new("Jukebox").in_player_menu());
//!   }
//!
//!   fn is_active(&self, ctx: &SystemContext) -> bool {
//!     ctx.states.get::<MachineActivity>().is_running("Jukebox")
//!   }
//! }
//! ```

mod activity_ext;
mod activity_menu_system;
mod machine_coordinator;

pub use activity_ext::*;
pub use activity_menu_system::*;
pub use machine_coordinator::*;

use std::collections::BTreeMap;

use frontbox_core::prelude::*;

/// What the machine is doing, set by `MachineCoordinator`. Read it with `ctx.states.get::<MachineActivity>()`, or
/// watch `StateChanged<MachineActivity>`.
///
/// Systems decide for themselves when to be active from it: attract mode while nothing is running, a jukebox while
/// it's what's running, a game manager for the game types that are its own. Whether a game is being played is
/// `GamePhase`'s to say.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MachineActivity {
  /// The game type the next game will be, or the one being played. Empty until one is registered.
  pub selected: &'static str,
  /// The name of the activity that's running: a game type while a game is played. `None` is attract mode.
  pub running: Option<&'static str>,
}

impl MachineActivity {
  /// Whether the activity named `name` is running
  pub fn is_running(&self, name: &str) -> bool {
    self.running == Some(name)
  }
}

/// The menu a player selects a game type or another activity from, set by `MachineCoordinator`. Read it with
/// `ctx.states.get::<ActivityMenu>()`, or watch `StateChanged<ActivityMenu>`. It's the same whatever the machine shows
/// it on: a system for the machine's display reads it and draws it.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct ActivityMenu {
  /// The names of the activities registered to be in the menu, in the order they were registered. They're here while
  /// the menu is closed too.
  pub activities: Vec<&'static str>,
  /// The activity that `choose` would select. `None` while the menu is closed.
  pub highlighted: Option<&'static str>,
  /// A line about each activity registered with one, by its name, for the menu to show under it
  pub descriptions: BTreeMap<&'static str, &'static str>,
}

impl ActivityMenu {
  /// The line the activity named `name` was registered with, if any
  pub fn description(&self, name: &str) -> Option<&'static str> {
    self.descriptions.get(name).copied()
  }

  pub fn is_open(&self) -> bool {
    self.highlighted.is_some()
  }

  /// Where the highlighted activity is in `activities`, from 0
  pub fn highlighted_index(&self) -> Option<usize> {
    let highlighted = self.highlighted?;
    self.activities.iter().position(|name| *name == highlighted)
  }
}

/// Something the machine can do, one at a time, as registered with `MachineCoordinator` by the system that runs it
/// (`ctx.register_activity`). It's known by its name from then on.
///
/// ```rust,ignore
/// ctx.register_activity(Activity::new("Jukebox").in_player_menu().description("Play any track"));
/// ctx.register_activity(Activity::new("LED Test"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
  pub name: &'static str,
  /// A line about it, for the player's menu to show under its name
  pub description: Option<&'static str>,
  /// Whether a player can choose it from the menu. Something for the operator, such as an LED test, isn't.
  pub in_player_menu: bool,
}

impl Activity {
  /// An activity that isn't in the player's menu, and runs when it's selected (`ctx.select_activity`)
  pub fn new(name: &'static str) -> Self {
    Self {
      name,
      description: None,
      in_player_menu: false,
    }
  }

  /// Lists it in the menu a player chooses from
  pub fn in_player_menu(mut self) -> Self {
    self.in_player_menu = true;
    self
  }

  /// A line about it for the menu to show under its name, such as "Everyone on one team"
  pub fn description(mut self, description: &'static str) -> Self {
    self.description = Some(description);
    self
  }
}
