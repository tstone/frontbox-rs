use frontbox_core::prelude::*;

use crate::ball_management::BallManagerExt;
use crate::*;

/// The game type registered unless `game_types` names others
pub const STANDARD_GAME_TYPE: &str = "Standard";

static PLAYER_GROUP_NAMES: [&str; 6] = [
  "player1", "player2", "player3", "player4", "player5", "player6",
];

/// CompetitiveGame runs a game of players competing against each other, taking turns
///
///   1. Systems are organized by player, so that each player can have their own set of systems that are active only during their turn.
///   2. Who is up: the next player in order, or the same one again on an extra ball
///   3. Starting and ending the game
///
/// It spawns two children that do the rest: a `TurnSystem`, which runs each turn, and a `ScoreSystem`, which keeps the
/// scores. The `ScoreSystem` is public, so every system finds it.
///
/// ## Outputs
/// When the first player is added, the game starts:
/// - Routine: `GameStarting` - Started at the root. The first turn begins on its `RoutineCompleted`, and players can
///   still be added while it runs.
///
/// For each turn, the current player's group is activated and the `TurnSystem` is started, so only that player's
/// systems take part in the turn's routines (`TurnStarting`, `BallDraining`, `TurnEnding`). See `TurnSystem` for what
/// a turn goes through. A tilt (`tilt`) ends it at once, with `TurnEndReason::Tilted`.
///
/// On `TurnCompleted` the turn advances: to the same player, if they have an extra ball to use
/// (`TurnStartReason::ExtraBall`), otherwise to the next player.
///
/// Once the last turn has completed, or the game is quit (`quit_game`, also on a slam tilt), play is over:
/// - Routine: `GameEnding` - Started at the root. The game stays started while it runs, so its participants
///   (high-score entry, say) can take their time without a new game starting.
/// The game ends on `GameEnding`'s `RoutineCompleted`: the player groups are despawned and the states reset before
/// anyone else hears it, so systems that only run outside a game hear it too.
///
/// ## Game types
/// It registers the game types it runs to `MachineCoordinator`, which starts a game by adding the first player:
/// "Standard" unless `game_types` names others.
///
/// ## States
/// Machine-wide, so every system reads them:
/// - `GamePhase` - Starting while `GameStarting` runs, then Active until play is over, then Ending while `GameEnding`
///   runs.
/// - `TurnPhase` - Set by its `TurnSystem`: the current turn's Starting, Active, and Ending.
///
/// ## Requires
/// - A `MachineCoordinator` and a `BallManager` at the root
pub struct CompetitiveGame {
  /// This is the template to spin up a new group for the player
  systems_template: Vec<ChildSystemContainer>,
  max_players: u8,
  /// Handed to the `TurnSystem` as it's spawned
  ball_in_play_switches: SwitchQ,
  /// The names of the game types this runs, registered to the coordinator
  game_types: Vec<&'static str>,
  session: Option<GameSession>,
  /// The id of each player's `Group`, a child of this system, by player index
  player_groups: Vec<u64>,
  handle: SystemHandle,
  /// The phase of the game. Kept here as well as set as a state, since a state reads as its old value until the run
  /// loop gets to it. Turns only move on while it's `Active`.
  game_phase: GamePhase,
}

impl CompetitiveGame {
  pub fn new(
    max_players: u8,
    player_template: Vec<ChildSystemContainer>,
    ball_in_play_switches: SwitchQ,
  ) -> Self {
    assert!(
      (1..=PLAYER_GROUP_NAMES.len()).contains(&(max_players as usize)),
      "max_players must be between 1 and {}, but was {max_players}",
      PLAYER_GROUP_NAMES.len()
    );
    Self {
      systems_template: player_template,
      max_players,
      ball_in_play_switches,
      game_types: vec![STANDARD_GAME_TYPE],
      session: None,
      player_groups: Vec::new(),
      handle: SystemHandle::default(),
      game_phase: GamePhase::None,
    }
  }

  /// The machine's tilt bob. Each player gets a `TiltSystem` reading it, which warns them on a swing and tilts them
  /// once they're out of warnings.
  pub fn tilt_bob(mut self, bob: impl Into<SwitchQ>) -> Self {
    self.add_player_system(TiltSystem::new(bob).into());
    self
  }

  /// The names of the game types this runs, in place of "Standard". The coordinator selects one by name, and its
  /// default must be among them.
  pub fn game_types(mut self, names: impl IntoIterator<Item = &'static str>) -> Self {
    self.game_types = names.into_iter().collect();
    self
  }

  fn player_group_name(player: u8) -> &'static str {
    PLAYER_GROUP_NAMES[player as usize]
  }

  fn start_game(&mut self, ctx: &ServiceContext) {
    let sys_ctx = ctx.for_system(self.handle);
    log::info!(target: "frontbox::game_manager", "Starting game with max players: {}", self.max_players);
    self.session = Some(GameSession::new(self.max_players));
    self.set_game_phase(GamePhase::Starting, ctx);

    ctx.metrics.begin_game();
    ctx.metrics.inc(&metrics::GAMES_STARTED);
    sys_ctx.routines.start(GameStarting);
  }

  /// `GameStarting` completed: the first turn begins
  fn start_first_turn(&mut self, ctx: &ServiceContext) {
    log::info!(target: "frontbox::game_manager", "Game started, beginning the first turn");
    self.set_game_phase(GamePhase::Active, ctx);
    self.start_turn(TurnStartReason::Ordered, ctx);
  }

  /// Whoever is up plays a turn: their group goes active, and the `TurnSystem` runs it
  fn start_turn(&mut self, reason: TurnStartReason, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    let session = self.session.as_ref().unwrap();
    let player = session.current_player();

    ctx.systems.activate(self.player_groups[player as usize]);
    ctx.metrics.set_player(player);
    ctx.metrics.inc(&metrics::TURNS_PLAYED);

    if let Some(team) = session.current_team() {
      ctx
        .systems
        .with::<ScoreSystem, _>(|score| score.set_team_up(team));
    }
    let turn = Turn {
      player,
      number: session.current_player_turn(),
      reason,
    };
    // the player's group is active by now, so its systems are the participants in the turn's routines
    ctx
      .systems
      .with::<TurnSystem, _>(|turns| turns.start(turn, ctx.into()));
  }

  fn set_game_phase(&mut self, game_phase: GamePhase, ctx: &ServiceContext) {
    self.game_phase = game_phase;
    ctx.for_system(self.handle).states.set(game_phase);
  }

  fn is_game_started(&self) -> bool {
    self.session.is_some()
  }

  /// Play has stopped: no more balls are launched, and a ball left in the plunge lane serves the next turn
  fn cancel_ejects(&self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    if let Some(mut ball_manager) = ctx.ball_manager() {
      ball_manager.cancel_ejects(ctx.into());
    }
  }

  /// The turn completed: the same player is up again on an extra ball, or the next player is, or the game is over
  fn advance_turn(&mut self, ctx: &ServiceContext) {
    let max_turn_count = ctx.config.get(&configs::TURN_COUNT);
    let session = if let Some(session) = &mut self.session {
      session
    } else {
      log::error!(target: "frontbox::game_manager", "Game state should have been initialized when starting the game");
      return;
    };

    let player = session.current_player();
    if session.use_extra_ball(player) {
      let remaining = session.extra_balls(player);
      log::info!(target: "frontbox::game_manager", "Using an extra ball, {} unused", remaining);
      ctx.metrics.inc(&metrics::EXTRA_BALLS);
      ctx.metrics.flush();
      ctx.for_system(self.handle).emit(ExtraBallUsed {
        player_index: player,
        remaining,
      });
      // the player's group stays active, as they're up again
      self.start_turn(TurnStartReason::ExtraBall, ctx);
      return;
    }

    ctx
      .for_system(self.handle)
      .systems
      .deactivate(self.player_groups[player as usize]);
    ctx.metrics.flush();

    // increment the previous player's turn before advancing to next player/turn
    session.increment_current_player_turn();
    session.advance_turn();

    // Verify we haven't gone over the turn limit
    if session.current_player_turn() >= max_turn_count {
      self.start_game_ending(GameEndReason::Completed, ctx);
      return;
    }

    log::info!(
      target: "frontbox::game_manager",
      "Advancing turn (player: {}, turn: {})",
      session.current_player(),
      session.current_player_turn()
    );

    self.start_turn(TurnStartReason::Ordered, ctx);
  }

  /// Play is over. The game stays started until `GameEnding` completes.
  fn start_game_ending(&mut self, reason: GameEndReason, ctx: &ServiceContext) {
    log::info!(target: "frontbox::game_manager", "Game ending ({:?})", reason);
    self.set_game_phase(GamePhase::Ending, ctx);
    self.cancel_ejects(ctx);

    let scores = self.scores(ctx);
    for (player, score) in scores.iter().enumerate() {
      ctx
        .metrics
        .record_for_player(&metrics::FINAL_SCORE, player as u8, *score);
    }
    ctx.metrics.end_game();

    ctx
      .for_system(self.handle)
      .routines
      .start(GameEnding { scores, reason });
  }

  /// `GameEnding` completed: the game is over. The coordinator waits for any balls still in play.
  fn end_game(&mut self, ctx: &ServiceContext) {
    log::info!(target: "frontbox::game_manager", "Game ended");
    let sys_ctx = &ctx.for_system(self.handle);
    for group in self.player_groups.drain(..) {
      sys_ctx.systems.despawn(group);
    }
    self.session = None;
    sys_ctx.systems.with::<ScoreSystem, _>(ScoreSystem::reset);
    self.set_game_phase(GamePhase::None, ctx);
    sys_ctx
      .systems
      .with::<TurnSystem, _>(|turns| turns.clear(ctx));
  }

  /// Each player's score, in player order: their team's
  fn scores(&self, ctx: &ServiceContext) -> Vec<u64> {
    let Some(session) = &self.session else {
      return Vec::new();
    };
    let team_scores = ctx
      .for_system(self.handle)
      .systems
      .with::<ScoreSystem, _>(|score| score.scores())
      .unwrap_or_default();
    session
      .players()
      .iter()
      .map(|player| team_scores.get(player.team as usize).copied().unwrap_or(0))
      .collect()
  }
}

impl System for CompetitiveGame {
  fn description() -> Option<&'static str> {
    Some("Runs a game where players take turns, each with their own score and balls")
  }

  fn provides(provides: &mut Provides<Self>) {
    provides.add::<dyn GameManager>(|s| s);
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
    ctx
      .systems
      .spawn(TurnSystem::new(self.ball_in_play_switches.clone()));
    // public, as systems all over the app score
    ctx.systems.spawn_public(ScoreSystem::new());
    for name in &self.game_types {
      ctx.register_activity(Activity::Game(name));
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    match self.game_phase {
      GamePhase::Starting => {
        if event.is::<RoutineCompleted<GameStarting>>() {
          self.start_first_turn(ctx.into());
        }
      }
      GamePhase::Ending => {
        if event.is::<RoutineCompleted<GameEnding>>() {
          self.end_game(ctx.into());
        }
      }
      GamePhase::Active => {
        if event.is::<TurnCompleted>() {
          self.advance_turn(ctx.into());
        }
      }
      GamePhase::None => {}
    }
  }
}

impl GameManager for CompetitiveGame {
  fn add_player(&mut self, ctx: &ServiceContext) -> bool {
    // checked here as well as through `PlayerEntry`, which reads as its old value until the run loop gets to it
    if !self.can_add_player() {
      log::warn!(target: "frontbox::game_manager", "A player can't be added now, ignored");
      return false;
    }
    if !self.is_game_started() {
      self.start_game(ctx);
    }

    let session = if let Some(session) = &mut self.session {
      session
    } else {
      log::error!(target: "frontbox::game_manager", "Game state should have been initialized when starting the game");
      return false;
    };

    let player = session.add_player();
    log::info!(
      target: "frontbox::game_manager",
      "Adding player to game (current count: {})",
      session.player_count()
    );

    // a copy of the template for the new player, in a group of their own that's only active during their turns
    let copy = self.systems_template.to_vec();
    let group_name = Self::player_group_name(player);

    let svc_ctx = ctx.for_system(self.handle);
    let group = svc_ctx.systems.spawn(
      Group::new(group_name, copy)
        .described("One player's own systems (modes, ball save, tilt), active during their turns"),
    );
    svc_ctx.systems.deactivate(group);
    self.player_groups.push(group);
    let team_count = session.team_count();
    svc_ctx
      .systems
      .with::<ScoreSystem, _>(|score| score.set_team_count(team_count));
    svc_ctx.emit(PlayerAdded);
    true
  }

  fn can_add_player(&self) -> bool {
    if self.game_phase == GamePhase::Ending {
      return false;
    }
    // if the game is started, then it must be the first player's turn on their first ball
    if let Some(session) = &self.session {
      return session.current_player() == 0
        && session.current_player_turn() == 0
        && session.player_count() < session.max_players();
    }

    true
  }

  fn quit_game(&mut self, reason: GameEndReason, ctx: &ServiceContext) {
    let Some(player) = self.session.as_ref().map(GameSession::current_player) else {
      return;
    };
    if self.game_phase == GamePhase::Ending {
      log::info!(target: "frontbox::game_manager", "Quit while the game is already ending, ignored");
      return;
    }

    log::info!(target: "frontbox::game_manager", "Quitting game ({:?})", reason);
    if reason == GameEndReason::Quit {
      ctx.metrics.inc(&metrics::GAMES_QUIT);
    }
    let ctx = &ctx.for_system(self.handle);
    // quit during GameStarting: no turn has begun, so there's none to end
    if self.game_phase == GamePhase::Active {
      // the turn is over without a TurnEnding; its group's systems stop as it deactivates
      ctx
        .systems
        .with::<TurnSystem, _>(|turns| turns.abort(ctx.into()));
      ctx.systems.deactivate(self.player_groups[player as usize]);
      ctx.metrics.flush();
    }
    self.start_game_ending(reason, ctx.into());
  }

  fn tilt(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    let playing = self.game_phase == GamePhase::Active
      && ctx
        .systems
        .with::<TurnSystem, _>(|turns| turns.is_playing())
        .unwrap_or(false);
    if !playing {
      log::info!(target: "frontbox::game_manager", "Tilt while no ball is being played, ignored");
      return;
    }
    let Some(player) = self.session.as_ref().map(GameSession::current_player) else {
      return;
    };

    log::info!(target: "frontbox::game_manager", "Player {} tilted", player + 1);
    ctx.metrics.inc(&metrics::TILTS);
    ctx.systems.with::<ScoreSystem, _>(ScoreSystem::set_tilted);
    ctx.emit(PlayerTilted {
      player_index: player,
    });
    ctx
      .systems
      .with::<TurnSystem, _>(|turns| turns.end(TurnEndReason::Tilted, ctx.into()));
  }

  fn add_player_system(&mut self, system: ChildSystemContainer) {
    self.systems_template.push(system);
  }

  fn session(&self) -> Option<&GameSession> {
    self.session.as_ref()
  }

  fn player_group(&self, player: u8) -> Option<u64> {
    self.player_groups.get(player as usize).copied()
  }

  fn grant_extra_ball(&mut self, ctx: &ServiceContext) -> bool {
    if self.game_phase != GamePhase::Active {
      log::warn!(target: "frontbox::game_manager", "An extra ball can only be granted during play, ignored");
      return false;
    }
    let Some(session) = &mut self.session else {
      return false;
    };

    let player = session.current_player();
    let max = ctx.config.get(&configs::MAX_EXTRA_BALLS);
    if session.extra_balls_granted(player) >= max {
      log::info!(target: "frontbox::game_manager", "Extra ball limit of {} reached, not granted", max);
      return false;
    }

    session.grant_extra_ball(player);
    let count = session.extra_balls(player);
    log::info!(target: "frontbox::game_manager", "Extra ball granted, {} unused", count);
    ctx.for_system(self.handle).emit(ExtraBallGranted {
      player_index: player,
      count,
    });
    true
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ball_management::{BallEnteredPlay, BallsExitedPlay, LaunchMethod};
  use crate::game_management::fake_balls::FakeBalls;

  fn done<E: Event>(routine: E, completion: RoutineCompletion) -> RoutineCompleted<E> {
    RoutineCompleted {
      routine,
      completion,
    }
  }

  /// A game with its `TurnSystem` and `ScoreSystem` beside it, where it finds them. Events aren't delivered, so a test
  /// hands each system what it would hear.
  struct Fixture {
    game: CompetitiveGame,
    ctx: TestContext,
    turns: SystemHandle,
  }

  impl Fixture {
    /// A one-player game of `turns` turns, with the first turn's ball in play
    fn playing(turns: u8) -> Self {
      let mut f = Self::started(turns);
      f.serve();
      f.ctx.routines_started();
      f
    }

    /// A one-player game of `turns` turns, with the first turn's `TurnStarting` running
    fn started(turns: u8) -> Self {
      let mut f = Self::starting(1, turns);
      f.event(done(GameStarting, RoutineCompletion::AllSteps));
      f
    }

    /// A game of up to `max_players` players and `turns` turns, with one player added and `GameStarting` running
    fn starting(max_players: u8, turns: u8) -> Self {
      let mut ctx = TestContext::default();
      ctx.svc_ctx().config.set(&configs::TURN_COUNT, turns);
      ctx.insert_system(FakeBalls::default());
      let turns = ctx.insert_system(TurnSystem::new(SwitchQ::names([])));
      ctx.insert_system(ScoreSystem::new());
      {
        // spawned, so the states it sets are kept
        let turns_ctx = ctx.svc_ctx().for_system(turns);
        turns_ctx
          .systems
          .expect::<TurnSystem>()
          .on_spawn(&turns_ctx);
      }
      let mut game = CompetitiveGame::new(max_players, Vec::new(), SwitchQ::names([]));
      game.on_spawn(&ctx.sys_ctx());
      game.add_player(&ctx.svc_ctx());
      Self { game, ctx, turns }
    }

    /// What the game hears
    fn event(&mut self, event: impl Event) {
      self.game.on_event(&event, &self.ctx.sys_ctx());
    }

    /// What the `TurnSystem` hears
    fn turn_event(&mut self, event: impl Event) {
      let ctx = self.ctx.svc_ctx().for_system(self.turns);
      ctx.systems.expect::<TurnSystem>().on_event(&event, &ctx);
    }

    /// The ball of the turn just started is served and enters play
    fn serve(&mut self) {
      let state = self.game.session().unwrap();
      let (current_player, turn) = (state.current_player(), state.current_player_turn());
      self.turn_event(done(
        TurnStarting {
          current_player,
          turn,
          reason: TurnStartReason::Ordered,
        },
        RoutineCompletion::AllSteps,
      ));
      self.turn_event(BallEnteredPlay {
        method: LaunchMethod::Manual,
        in_play: 1,
      });
    }

    /// The turn completes, as the `TurnSystem` reports once its ball has drained
    fn play_out_turn(&mut self) {
      self.complete_turn(TurnEndReason::Drained);
    }

    fn complete_turn(&mut self, reason: TurnEndReason) {
      self.event(TurnCompleted { reason });
    }

    fn is_playing(&self) -> bool {
      self
        .ctx
        .sys_ctx()
        .systems
        .expect::<TurnSystem>()
        .is_playing()
    }

    fn add_points(&self, points: u64) {
      self.ctx.sys_ctx().add_points(points);
    }

    fn score(&self) -> u64 {
      self.game.scores(&self.ctx.svc_ctx())[0]
    }

    /// The reasons of the `TurnEnding` routines started since the last check
    fn turn_endings(&mut self) -> Vec<TurnEndReason> {
      self
        .ctx
        .routines_started()
        .iter()
        .filter_map(|routine| routine.downcast_ref::<TurnEnding>())
        .map(|t| t.reason)
        .collect()
    }

    /// The `GameEnding` routines started since the last check
    fn game_endings(&mut self) -> Vec<GameEnding> {
      self
        .ctx
        .routines_started()
        .iter()
        .filter_map(|routine| routine.downcast_ref::<GameEnding>().cloned())
        .collect()
    }

    /// The `TurnStarting` routines started since the last check, as (player, turn, reason)
    fn turn_startings(&mut self) -> Vec<(u8, u8, TurnStartReason)> {
      self
        .ctx
        .routines_started()
        .iter()
        .filter_map(|routine| routine.downcast_ref::<TurnStarting>())
        .map(|t| (t.current_player, t.turn, t.reason))
        .collect()
    }
  }

  #[test]
  fn an_extra_ball_starts_another_turn_for_the_same_player() {
    let mut f = Fixture::playing(1);
    assert!(f.game.grant_extra_ball(&f.ctx.svc_ctx()));
    f.play_out_turn();

    assert_eq!(
      f.game.game_phase,
      GamePhase::Active,
      "the last turn's extra ball is still played"
    );
    assert_eq!(
      f.turn_startings(),
      vec![(0, 0, TurnStartReason::ExtraBall)],
      "same player, same turn number"
    );
    assert_eq!(f.game.session().unwrap().extra_balls(0), 0);

    f.serve();
    f.play_out_turn();
    assert_eq!(f.game_endings().len(), 1, "no extra ball left");
  }

  #[test]
  fn granting_and_using_extra_balls_emit_events() {
    let mut f = Fixture::playing(1);
    f.game.grant_extra_ball(&f.ctx.svc_ctx());
    f.game.grant_extra_ball(&f.ctx.svc_ctx());
    f.play_out_turn();

    let events = f.ctx.events_emitted();
    let granted: Vec<_> = events
      .iter()
      .filter_map(|e| e.event.downcast_ref::<ExtraBallGranted>())
      .map(|e| (e.player_index, e.count))
      .collect();
    let used: Vec<_> = events
      .iter()
      .filter_map(|e| e.event.downcast_ref::<ExtraBallUsed>())
      .map(|e| (e.player_index, e.remaining))
      .collect();
    assert_eq!(granted, vec![(0, 1), (0, 2)]);
    assert_eq!(used, vec![(0, 1)]);
  }

  #[test]
  #[should_panic(expected = "max_players must be between 1 and 6")]
  fn more_players_than_there_are_player_groups_panics() {
    CompetitiveGame::new(7, Vec::new(), SwitchQ::names([]));
  }

  #[test]
  fn a_player_system_added_at_setup_joins_the_template() {
    let mut game = CompetitiveGame::new(2, Vec::new(), SwitchQ::names([]));
    game.add_player_system(TiltSystem::new(SwitchQ::name("tilt_bob")).into());
    assert_eq!(game.systems_template.len(), 1);
  }

  #[test]
  fn the_next_player_is_up_once_a_turn_completes() {
    let mut f = Fixture::starting(2, 3);
    f.game.add_player(&f.ctx.svc_ctx());
    f.event(done(GameStarting, RoutineCompletion::AllSteps));
    assert_eq!(f.turn_startings(), vec![(0, 0, TurnStartReason::Ordered)]);

    f.play_out_turn();
    assert_eq!(f.turn_startings(), vec![(1, 0, TurnStartReason::Ordered)]);

    f.play_out_turn();
    assert_eq!(f.turn_startings(), vec![(0, 1, TurnStartReason::Ordered)]);
  }

  #[test]
  fn an_extra_ball_keeps_the_same_player_up() {
    let mut f = Fixture::starting(2, 3);
    f.game.add_player(&f.ctx.svc_ctx());
    f.event(done(GameStarting, RoutineCompletion::AllSteps));
    f.serve();
    f.ctx.routines_started();

    f.game.grant_extra_ball(&f.ctx.svc_ctx());
    f.play_out_turn();
    assert_eq!(f.turn_startings(), vec![(0, 0, TurnStartReason::ExtraBall)]);

    f.serve();
    f.play_out_turn();
    assert_eq!(f.turn_startings(), vec![(1, 0, TurnStartReason::Ordered)]);
  }

  #[test]
  fn an_extra_ball_granted_while_turn_ending_runs_is_used_for_the_next_turn() {
    let mut f = Fixture::playing(1);
    f.turn_event(BallsExitedPlay {
      count: 1,
      in_play: 0,
    });
    f.turn_event(done(
      BallDraining {
        current_player: 0,
        turn: 0,
        count: 1,
        in_play: 0,
      },
      RoutineCompletion::AllSteps,
    ));
    assert_eq!(f.turn_endings(), vec![TurnEndReason::Drained]);

    assert!(f.game.grant_extra_ball(&f.ctx.svc_ctx()));
    f.play_out_turn();
    assert!(f.game_endings().is_empty());
    assert_eq!(f.game.session().unwrap().extra_balls(0), 0);
  }

  #[test]
  fn extra_balls_are_limited_per_game() {
    let mut f = Fixture::playing(3);
    f.ctx.svc_ctx().config.set(&configs::MAX_EXTRA_BALLS, 1);
    assert!(f.game.grant_extra_ball(&f.ctx.svc_ctx()));
    assert!(!f.game.grant_extra_ball(&f.ctx.svc_ctx()));
    assert_eq!(f.game.session().unwrap().extra_balls(0), 1);

    f.play_out_turn();
    f.serve();
    assert!(
      !f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      "using one doesn't make room for another"
    );
  }

  #[test]
  fn extra_balls_cannot_be_granted_before_the_first_turn() {
    let mut f = Fixture::starting(1, 3);
    assert!(!f.game.grant_extra_ball(&f.ctx.svc_ctx()));
  }

  #[test]
  fn the_last_turn_starts_game_ending() {
    let mut f = Fixture::playing(1);
    f.add_points(100);
    f.play_out_turn();

    let endings = f.game_endings();
    assert_eq!(endings.len(), 1);
    assert_eq!(endings[0].reason, GameEndReason::Completed);
    assert_eq!(endings[0].scores, vec![100]);
  }

  #[test]
  fn each_player_scores_on_their_own_turn() {
    let mut f = Fixture::starting(2, 1);
    f.game.add_player(&f.ctx.svc_ctx());
    f.event(done(GameStarting, RoutineCompletion::AllSteps));
    f.add_points(100);
    f.play_out_turn();
    f.add_points(30);
    f.play_out_turn();

    assert_eq!(f.game_endings()[0].scores, vec![100, 30]);
  }

  #[test]
  fn starting_a_game_starts_game_starting() {
    let mut f = Fixture::starting(1, 1);
    let started = f.ctx.routines_started();
    assert_eq!(started.len(), 1);
    assert!(started[0].is::<GameStarting>());
    assert_eq!(f.game.game_phase, GamePhase::Starting);
    assert!(!f.is_playing());
  }

  #[test]
  fn the_first_turn_starts_once_game_starting_completes() {
    let mut f = Fixture::starting(1, 1);
    f.ctx.routines_started();

    f.event(done(GameStarting, RoutineCompletion::AllSteps));
    assert_eq!(f.game.game_phase, GamePhase::Active);
    let started = f.ctx.routines_started();
    assert_eq!(started.len(), 1);
    assert!(started[0].is::<TurnStarting>());
  }

  #[test]
  fn players_can_be_added_while_game_starting_runs() {
    let mut f = Fixture::starting(2, 1);
    assert!(f.game.can_add_player());
    f.game.add_player(&f.ctx.svc_ctx());
    assert_eq!(f.game.session().unwrap().player_count(), 2);
    assert!(
      f.ctx
        .routines_started()
        .iter()
        .all(|routine| !routine.is::<TurnStarting>()),
      "no turn starts while GameStarting runs"
    );
  }

  #[test]
  fn quitting_while_game_starting_runs_starts_game_ending() {
    let mut f = Fixture::starting(1, 3);
    f.game.quit_game(GameEndReason::Quit, &f.ctx.svc_ctx());

    let endings = f.game_endings();
    assert_eq!(endings.len(), 1);
    assert_eq!(endings[0].reason, GameEndReason::Quit);

    f.event(done(GameStarting, RoutineCompletion::AllSteps));
    assert!(
      f.ctx
        .routines_started()
        .iter()
        .all(|routine| !routine.is::<TurnStarting>()),
      "GameStarting completing after a quit is ignored"
    );
  }

  #[test]
  fn the_game_is_ending_while_game_ending_runs() {
    let mut f = Fixture::playing(1);
    f.play_out_turn();
    assert_eq!(f.game.game_phase, GamePhase::Ending);

    let ending = f.game_endings().remove(0);
    f.event(done(ending, RoutineCompletion::AllSteps));
    assert_eq!(f.game.game_phase, GamePhase::None);
  }

  #[test]
  fn the_phases_and_scores_are_reset_once_the_game_ends() {
    let mut f = Fixture::started(1);
    f.serve();
    f.add_points(100);
    f.play_out_turn();
    f.ctx.apply_states();
    assert!(f.ctx.sys_ctx().states.is(TurnPhase::Active));

    let ending = GameEnding {
      scores: vec![100],
      reason: GameEndReason::Completed,
    };
    f.event(done(ending, RoutineCompletion::AllSteps));
    f.ctx.apply_states();
    let ctx = f.ctx.sys_ctx();
    assert_eq!(f.game.game_phase, GamePhase::None);
    assert!(ctx.states.is(TurnPhase::None));
    assert!(ctx.systems.expect::<ScoreSystem>().scores().is_empty());
  }

  #[test]
  fn the_game_stays_started_until_game_ending_completes() {
    let mut f = Fixture::playing(1);
    f.play_out_turn();
    let ending = f.game_endings().remove(0);
    assert!(f.game.is_game_started());
    assert!(!f.game.can_add_player(), "no new game during GameEnding");

    f.event(done(ending, RoutineCompletion::AllSteps));
    assert!(!f.game.is_game_started());
  }

  #[test]
  fn adding_a_player_while_the_game_is_ending_is_ignored() {
    let mut f = Fixture::playing(1);
    f.play_out_turn();

    f.game.add_player(&f.ctx.svc_ctx());
    assert_eq!(f.game.session().unwrap().player_count(), 1);
  }

  #[test]
  fn turns_before_the_last_do_not_end_the_game() {
    let mut f = Fixture::playing(2);
    f.play_out_turn();
    assert!(f.game_endings().is_empty());
  }

  #[test]
  fn quitting_mid_turn_starts_game_ending() {
    let mut f = Fixture::playing(3);
    f.game.quit_game(GameEndReason::Quit, &f.ctx.svc_ctx());

    let endings = f.game_endings();
    assert_eq!(endings.len(), 1);
    assert_eq!(endings[0].reason, GameEndReason::Quit);
    assert!(!f.is_playing(), "the turn was aborted");
  }

  #[test]
  fn the_turn_is_ignored_once_the_game_is_ending() {
    let mut f = Fixture::playing(3);
    f.game.quit_game(GameEndReason::Quit, &f.ctx.svc_ctx());
    f.ctx.routines_started();

    f.turn_event(BallsExitedPlay {
      count: 1,
      in_play: 0,
    });
    assert!(f.ctx.routines_started().is_empty(), "no BallDraining");

    // a turn that completed just as the game was quit
    f.play_out_turn();
    assert!(f.turn_startings().is_empty());
  }

  #[test]
  fn quitting_while_the_game_is_ending_is_ignored() {
    let mut f = Fixture::playing(1);
    f.play_out_turn();
    f.game_endings();

    f.game.quit_game(GameEndReason::Quit, &f.ctx.svc_ctx());
    assert!(f.game_endings().is_empty());
  }

  #[test]
  fn a_tilt_starts_turn_ending_at_once() {
    let mut f = Fixture::playing(3);
    f.game.tilt(&f.ctx.svc_ctx());

    assert!(!f.is_playing());
    assert_eq!(f.turn_endings(), vec![TurnEndReason::Tilted]);
  }

  #[test]
  fn a_tilt_emits_player_tilted() {
    let mut f = Fixture::playing(3);
    f.game.tilt(&f.ctx.svc_ctx());

    let tilted: Vec<_> = f
      .ctx
      .events_emitted()
      .iter()
      .filter_map(|e| e.event.downcast_ref::<PlayerTilted>())
      .map(|e| e.player_index)
      .collect();
    assert_eq!(tilted, vec![0]);
  }

  #[test]
  fn a_tilt_before_the_ball_is_served_is_ignored() {
    let mut f = Fixture::started(3);
    f.ctx.routines_started();
    f.game.tilt(&f.ctx.svc_ctx());

    assert!(f.turn_endings().is_empty());
    f.add_points(10);
    assert_eq!(f.score(), 10, "points still count");
  }

  #[test]
  fn a_second_tilt_is_ignored() {
    let mut f = Fixture::playing(3);
    f.game.tilt(&f.ctx.svc_ctx());
    f.game.tilt(&f.ctx.svc_ctx());
    assert_eq!(f.turn_endings().len(), 1);
  }

  #[test]
  fn points_are_ignored_for_the_rest_of_a_tilted_turn() {
    let mut f = Fixture::playing(3);
    f.add_points(100);
    f.game.tilt(&f.ctx.svc_ctx());
    f.add_points(50);
    assert_eq!(f.score(), 100);

    f.complete_turn(TurnEndReason::Tilted);
    f.serve();
    f.add_points(10);
    assert_eq!(f.score(), 110, "the next turn scores");
  }

  #[test]
  fn a_tilted_turn_still_uses_an_extra_ball() {
    let mut f = Fixture::playing(3);
    f.game.grant_extra_ball(&f.ctx.svc_ctx());
    f.game.tilt(&f.ctx.svc_ctx());
    f.ctx.routines_started();

    f.complete_turn(TurnEndReason::Tilted);
    assert_eq!(f.turn_startings(), vec![(0, 0, TurnStartReason::ExtraBall)]);
  }

  #[test]
  fn a_slam_tilt_ends_the_game() {
    let mut f = Fixture::playing(3);
    f.game
      .quit_game(GameEndReason::SlamTilted, &f.ctx.svc_ctx());

    let endings = f.game_endings();
    assert_eq!(endings.len(), 1);
    assert_eq!(endings[0].reason, GameEndReason::SlamTilted);
  }
}
