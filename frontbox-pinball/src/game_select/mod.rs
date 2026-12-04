//! Which game type the next game is, the menu a player picks from, and when a game can start.
//!
//! What the machine is doing is the [`MachineProgram`] slot, which core keeps: a game, a jukebox, a coil test, or nothing,
//! which is attract mode. Each of those is a system of its own that holds the slot while it runs, and is active only
//! then (`ctx.slots.holds::<MachineProgram>()`). The game manager claims it when a game starts and releases it when the game
//! is over.
//!
//! `GameSelectSystem` (at the root) does what's around that for a pinball machine:
//! 1. **Keeps the selected game type**, published as [`SelectedGameType`]: the default at boot and after anything
//!    ends, or another chosen from the menu or with `select_game_type`. The game types are the game manager's
//!    (`GameManager::game_types`). Selecting one starts nothing.
//! 2. **Starts games.** `ctx.add_player()` comes here. With nothing holding the slot, the balls that are home are
//!    taken as all there are (`establish_ball_count`), and the player is passed to the game manager, which starts a
//!    game of the selected type. During a game, they're passed to the game manager to join it.
//! 3. **Publishes `PlayerEntry`**, whether a player can be added: nothing holds the slot, the menu is closed and the
//!    balls are home, or the running game says one can join (`GameManager::can_add_player`).
//! 4. **Waits for balls** after a program ends with some still in play (a game quit during multiball). No player
//!    can be added until they come home, or for 30 seconds at most.
//! 5. **Runs the menu**, where a player picks a game type, or something else the app lists for them with
//!    `menu_program`, such as a jukebox. It opens with nothing holding the slot, from a held button
//!    (`menu_opens_when_held`) or `ctx.open_program_menu()`, and no player can be added while it's open. The
//!    system moves the highlight and takes the choice, with the buttons named by `menu_switches`, and publishes
//!    [`ProgramMenu`]. It takes the buttons but draws nothing: another system shows the state (`ProgramMenuScreenSystem`).
//!
//! # Who reads what
//! - Attract mode (`AttractSystem`) runs while nothing holds the slot.
//! - The menu's scenes (`ProgramMenuScreenSystem`) read [`ProgramMenu`].
//! - `CreditsSystem` reads `PlayerEntry`, and adds a player with `ctx.add_player()`.
//! - A game manager reads [`SelectedGameType`] as a game starts: `CompetitiveGame` deals the players into the teams
//!   that game type names.
//!
//! ```rust,ignore
//! app.system(
//!   GameSelectSystem::new("Standard").menu_program(
//!     MenuProgram::new("Jukebox", |ctx| ctx.systems.with::<Jukebox, _>(|jukebox| jukebox.start(ctx.into())).unwrap_or(false))
//!       .description("Play any track"),
//!   ),
//! );
//! app.system(
//!   CompetitiveGame::new(4, team_systems, in_play_switches)
//!     .game_types(["Standard".into(), GameType::new("Co-op").teams(1)]),
//! );
//! app.system(Jukebox::new());
//! ```

mod game_select_ext;
mod game_select_system;
mod program_menu_screen_system;

pub use game_select_ext::*;
pub use game_select_system::*;
pub use program_menu_screen_system::*;

use std::collections::BTreeMap;

use frontbox_core::prelude::*;

/// The game type the next game will be, or the one being played, set by `GameSelectSystem`. Empty until the game
/// manager is running. Read it with `ctx.states.get::<SelectedGameType>()`, or watch
/// `StateChanged<SelectedGameType>`.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SelectedGameType(pub &'static str);

/// The menu a player picks a game type or another program from, set by `GameSelectSystem`. Read it with
/// `ctx.states.get::<ProgramMenu>()`, or watch `StateChanged<ProgramMenu>`. It's the same whatever the machine shows
/// it on: a system for the machine's display reads it and draws it.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct ProgramMenu {
  /// The names of what's in the menu: the game manager's game types, then what the app listed with `menu_program`.
  /// They're here while the menu is closed too.
  pub programs: Vec<&'static str>,
  /// The one that `choose` would pick. `None` while the menu is closed.
  pub highlighted: Option<&'static str>,
  /// A line about each one that has one, by its name, for the menu to show under it
  pub descriptions: BTreeMap<&'static str, &'static str>,
}

impl ProgramMenu {
  /// The line about the one named `name`, if it has one
  pub fn description(&self, name: &str) -> Option<&'static str> {
    self.descriptions.get(name).copied()
  }

  pub fn is_open(&self) -> bool {
    self.highlighted.is_some()
  }

  /// Where the highlighted one is in `programs`, from 0
  pub fn highlighted_index(&self) -> Option<usize> {
    let highlighted = self.highlighted?;
    self.programs.iter().position(|name| *name == highlighted)
  }
}
