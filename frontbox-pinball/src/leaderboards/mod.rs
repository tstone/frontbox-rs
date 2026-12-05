//! # Leaderboards
//!
//! High scores, and every other record a machine keeps: the top scores under a grand champion, a mode's champion, the
//! fastest completion of something, the most loops in a game. Each is a [`Leaderboard`], and [`LeaderboardsSystem`]
//! (at the root) keeps them all, saved to one file.
//!
//! ### Declaring Leaderboards
//!
//! Leaderboards are declared as statics, like metrics and operator configs. The static is how a board is named
//! everywhere else, so nothing depends on two strings matching.
//!
//! ```rust
//! # use frontbox_pinball::*;
//! # use std::sync::LazyLock;
//! # use std::time::Duration;
//! pub static HIGH_SCORES: LazyLock<Leaderboard<u64>> = LazyLock::new(|| {
//!   Leaderboard::highest("High Scores", 5)
//!     .key("high_scores")
//!     .rank_titles(["Grand Champion"]) // the ranks below it are #1 to #4
//!     .defaults([("AAA", 50_000_000), ("BBB", 40_000_000), ("CCC", 30_000_000)])
//! });
//!
//! pub static LOOP_CHAMPION: LazyLock<Leaderboard<u32>> =
//!   LazyLock::new(|| Leaderboard::highest("Loop Champion", 1).key("loop_champion"));
//!
//! pub static CRYPT_FASTEST: LazyLock<Leaderboard<Duration>> =
//!   LazyLock::new(|| Leaderboard::lowest("Fastest Crypt", 1).key("crypt_fastest"));
//! ```
//!
//! The value's type says what's being compared: `u64` for points, `u32` for a count, `Duration` for a time, or any
//! type implementing [`LeaderboardValue`]. `highest` ranks larger values first, and `lowest` smaller ones.
//!
//! The app lists the boards on the system, in the order they're shown. `final_scores` is a board the system fills in
//! itself, with each player's score when the game ends:
//!
//! ```rust,ignore
//! app.system(
//!   LeaderboardsSystem::new("leaderboards.toml")
//!     .final_scores(&HIGH_SCORES)
//!     .board(&LOOP_CHAMPION)
//!     .board(&CRYPT_FASTEST)
//!     .initials_entry(LEFT_FLIPPER.q(), RIGHT_FLIPPER.q(), START_BUTTON.q()),
//! );
//! app.routine::<GameEnding>(routine![LeaderboardsSystem]);
//! app.system(InitialsEntryScreenSystem::new());
//! ```
//!
//! ### During a Game
//!
//! The system that knows a value submits it for the player who earned it, whenever it likes. Only a player's best
//! value for a board is kept, so a running count can be submitted each time it goes up.
//!
//! ```rust,ignore
//! ctx.systems.with::<LeaderboardsSystem, _>(|boards| boards.submit(&LOOP_CHAMPION, player, self.loops));
//! ```
//!
//! Nothing is saved yet: submissions are held until the game ends, and dropped when the next one starts.
//!
//! ### At Game End
//!
//! Every player's submissions are ranked together against the boards as they stand. Each player who made one enters
//! their initials once, in player order, and they go on every board the player made.
//!
//! ### Teams
//!
//! In a game with teams (`GameType::teams`), a place is earned by a team: the best of what its players submitted, and
//! their shared score. Each teammate enters their initials, and the entry holds all of them ("TMS & JKL").
//!
//! Every board is kept twice, once for players on their own and once for teams of more than one, so a team is never
//! ranked against a player. The app declares each board once, and the system files an entry by who earned it. The
//! boards for teams have none of the defaults, and are read with `team_standings` and `team_entries`. A player who
//! is the only one on their team is ranked with the players on their own.
//!
//! [`LeaderboardsSystem`] takes the initials as its step of the `GameEnding` routine, with the buttons given to
//! `initials_entry`: two change the letter (and keep changing it while held), and one accepts it. From the second
//! letter on, `<` is among the choices, and accepting it goes back a letter. A player who presses nothing for the
//! `INITIALS_ENTRY_TIMEOUT` operator config (a minute, unless changed) gets the initials as they stand. No initials
//! are taken after a slam tilt. [`InitialsEntered`] is emitted for each player.
//!
//! Each press plays one of the menu sounds from `frontbox_display::bundled_sounds`: `MENU_UP` and `MENU_DOWN` as the
//! letter changes, `MENU_SELECT` as one is accepted, and `MENU_BACK` as `<` is accepted. A game's file at the same path
//! replaces it.
//!
//! What's being entered is published as the [`InitialsEntry`] state, which is the same whatever the machine shows it
//! on. A system for the machine's display reads it and draws it: `InitialsEntryScreenSystem`, with a scene. Initials
//! can be entered with nothing drawing them.
//!
//! A game that takes initials some other way leaves out `initials_entry`, and does it itself:
//!
//! ```rust,ignore
//! let placements = boards.placements(); // who made which board, and at what rank
//! // ...for each player in it, once their initials are in:
//! boards.enter_initials(player, "TMS");
//! ```
//!
//! ### Storage
//!
//! The file holds only what players have earned, each entry with its initials, value and when it was entered. A
//! board's defaults stay in its declaration, and are ranked alongside the earned entries each time the board is read,
//! so changing a board's defaults or size takes effect without touching the file. An earned entry has to beat a
//! value to rank above it; on a tie the older entry stays ahead.

mod initials_entry_screen_system;
mod initials_input;
mod leaderboard;
mod leaderboards_system;

pub use initials_entry_screen_system::*;
pub use initials_input::*;
pub use leaderboard::*;
pub use leaderboards_system::*;

use frontbox_core::prelude::*;

/// The initials a player is entering, set by [`LeaderboardsSystem`]. `None` while no one is. Read it with
/// `ctx.states.get::<InitialsEntry>()`, or watch `StateChanged<InitialsEntry>`. It's the same whatever the machine
/// shows it on: a system for the machine's display reads it and draws it.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct InitialsEntry(pub Option<InitialsEntryView>);

/// What's shown of a player's initials as they enter them, in the [`InitialsEntry`] state
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct InitialsEntryView {
  /// Whose initials these are, 0 for player 1
  pub player: u8,
  /// What the player made, which their initials go on: "Grand Champion", or "Team Grand Champion" on the board kept
  /// for teams
  pub titles: Vec<String>,
  /// What's shown at each position: the accepted letters, then the one being chosen (which can be [`BACK`]). `None`
  /// for a position not reached yet.
  pub letters: [Option<char>; INITIALS_LENGTH],
  /// Which initial is being chosen, from 0
  pub cursor: usize,
}

/// Emitted when a player's initials are in, whether they entered them all or ran out of time. They're on the boards
/// by now for a player on their own, and once the last teammate's are in for a team.
#[derive(serde::Serialize, Event)]
pub struct InitialsEntered {
  /// 0 for player 1
  pub player: u8,
  pub initials: String,
}
