//! What the machine is doing, and what it does next.
//!
//! `MachineCoordinator` (at the root) is the one place that knows which game type is selected and whether a game or
//! a utility (a jukebox, an LED test) is running. It runs none of them. Each activity is a system of its own, which
//! reads [`MachineActivity`] and decides for itself when to be active.
//!
//! # What the coordinator does
//! 1. **Keeps the registered activities.** A system registers what it runs as it spawns (`ctx.register_activity`):
//!    a game manager its game types, a utility itself. A registration lasts until that system is despawned. The
//!    coordinator is added to the app before the systems that register with it.
//! 2. **Keeps the selection.** One game type is selected: the default at boot and after anything ends, or another
//!    chosen with `select`. Selecting a game type starts nothing. Selecting a utility runs it at once.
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
//! 7. **Notices endings.** A game is over when `GamePhase` goes back to `None`. A utility is over when its system
//!    says so (`ctx.end_utility()`), which only the system that registered it can do.
//!
//! # Who reads the state
//! - Attract mode (`AttractSystem`, `DmdAttractSystem`) stays off while a utility runs.
//! - A utility is active while `MachineActivity::is_utility` names it.
//! - `CreditsSystem` reads `PlayerEntry`, and adds a player with `ctx.add_player()`.
//! - A game manager doesn't read it yet: it's started by the call in 4, and runs every game type the same way.
//!
//! ```rust,ignore
//! app.system(MachineCoordinator::new("Standard"));
//! app.system(CompetitiveGame::new(4, player_systems, in_play_switches).game_types(["Standard", "Co-op"]));
//! app.system(JukeboxSystem::new());
//!
//! impl System for JukeboxSystem {
//!   fn on_spawn(&mut self, ctx: &SystemContext) {
//!     ctx.register_activity(Activity::Utility("Jukebox"));
//!   }
//!
//!   fn is_active(&self, ctx: &SystemContext) -> bool {
//!     ctx.states.get::<MachineActivity>().is_utility("Jukebox")
//!   }
//! }
//! ```

mod activity_ext;
mod machine_coordinator;

pub use activity_ext::*;
pub use machine_coordinator::*;

use frontbox_core::prelude::*;

/// What the machine is doing, set by `MachineCoordinator`. Read it with `ctx.states.get::<MachineActivity>()`, or
/// watch `StateChanged<MachineActivity>`.
///
/// Systems decide for themselves when to be active from it: attract mode while nothing is running, a jukebox while
/// it's the utility that's running, a game manager for the game types that are its own.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MachineActivity {
  /// The game type the next game will be, or the one being played. Empty until one is registered.
  pub selected: &'static str,
  /// The activity that's running. `None` is attract mode: no game, and no utility.
  pub running: Option<Activity>,
}

impl MachineActivity {
  /// Whether the utility named `name` is running
  pub fn is_utility(&self, name: &str) -> bool {
    matches!(self.running, Some(Activity::Utility(running)) if running == name)
  }

  /// Whether any utility is running
  pub fn is_any_utility(&self) -> bool {
    matches!(self.running, Some(Activity::Utility(_)))
  }

  /// Whether a game is running, of any type
  pub fn is_game(&self) -> bool {
    matches!(self.running, Some(Activity::Game(_)))
  }
}

/// Something the machine can do, one at a time, by its name
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  /// A game type: standard, teams, tournament. Players are added to it, for a credit unless on free play.
  Game(&'static str),
  /// Something that isn't a game: a jukebox, an LED test. It runs as soon as it's selected.
  Utility(&'static str),
}

impl Activity {
  pub fn name(&self) -> &'static str {
    match self {
      Activity::Game(name) | Activity::Utility(name) => name,
    }
  }
}
