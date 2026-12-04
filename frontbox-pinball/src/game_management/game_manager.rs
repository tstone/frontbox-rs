use frontbox_core::prelude::*;

use crate::{ExtraBallAward, GameEndReason, GameSession, GameType};

/// The game manager runs the game: its players, who is up, and extra balls. `CompetitiveGame` is the standard one.
/// It spawns a `TurnSystem` to run each turn and a `ScoreSystem` to keep the scores, as its children. The
/// `ScoreSystem` is spawned public (`ctx.systems.spawn_public`), so any system can score.
///
/// Its game types (`game_types`) are what `GameSelectSystem` offers in the menu, and it starts a game
/// of the selected type by adding the first player. The game manager holds the [`MachineProgram`] slot from when the game
/// starts until it's over, so nothing else runs meanwhile.
///
/// Other systems find it by this trait, `ctx.systems.get_dyn::<dyn GameManager>()` or `ctx.game_manager()`, so an
/// implementation lists it in [`System::provides`]. Making the playfield live for each turn is `PlayfieldDrivers`'s
/// job, not the game manager's.
pub trait GameManager: SpawnableSystem {
  /// Adds a player to the game. Starts the game automatically if one has not yet been started. Does nothing if no
  /// player can be added right now; `can_add_player` says whether one can. Returns whether a player was added.
  ///
  /// Called by `GameSelectSystem`. Everything else adds a player with `ctx.add_player()`, which goes through it.
  fn add_player(&mut self, ctx: &ServiceContext) -> bool;
  /// Whether a player can be added right now. `GameSelectSystem` publishes `PlayerEntry` from this.
  fn can_add_player(&self) -> bool;
  /// The game types a game can be, which the menu lists for a player to pick from. Which one the next game is, is
  /// `SelectedGameType`.
  fn game_types(&self) -> &[GameType];
  /// Ends the game in progress early, skipping the rest of the current turn. `GameEnding` still runs, with `reason`
  /// (`GameEndReason::Quit`, or `SlamTilted`). Does nothing if no game is started, or it's already ending.
  fn quit_game(&mut self, reason: GameEndReason, ctx: &ServiceContext);
  /// The current player tilts: their turn ends at once (`TurnEndReason::Tilted`), points are ignored for the rest of
  /// it, and drains can't be saved. Does nothing unless the turn's ball has been served, or once the turn is ending.
  fn tilt(&mut self, ctx: &ServiceContext);

  fn session(&self) -> Option<&GameSession>;

  /// The id of the team's `Group`, which holds its copy of the team systems (modes, progress). A system outside it
  /// looks up one of the team's systems with `ctx.systems.get_in::<T>(group)`. `None` with no game started, or no
  /// such team. A player's team is `session().player(player).team`.
  fn team_group(&self, team: u8) -> Option<u64>;

  /// The team each player would be on in a game of type `game_type`, by player, for as many players as a game takes:
  /// `[0, 1, 0, 1]` for two teams of two. A menu shows it so players see how they'd line up. `None` if `game_type`
  /// isn't one of this game manager's.
  fn team_layout(&self, _game_type: &str) -> Option<Vec<u8>> {
    None
  }

  /// The id of the player's `Group`, which holds their copy of the player systems (tilt). `None` with no game
  /// started, no such player, or no player systems.
  fn player_group(&self, player: u8) -> Option<u64>;

  /// Give the current player an extra ball to be used after the current turn ends, or points in its place once they're
  /// at the `MAX_EXTRA_BALLS` limit
  fn grant_extra_ball(&mut self, ctx: &ServiceContext) -> ExtraBallAward;
}
