use frontbox_core::prelude::*;

/// Whether a player can be added, set by `GameSelectSystem`: by pressing start, say. Read it with
/// `ctx.states.get::<PlayerEntry>()`, or watch `StateChanged<PlayerEntry>`.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PlayerEntry {
  /// No player can be added: the first turn is over, the game is full, it's ending, something that isn't a game is running, the activity
  /// menu is open, or balls from the last game are still coming home. Also the case with no `GameSelectSystem` running.
  #[default]
  Closed,
  /// A player can be added. With no game started, adding one starts a game; otherwise they join the game in progress,
  /// up until the first turn ends.
  Open,
}
