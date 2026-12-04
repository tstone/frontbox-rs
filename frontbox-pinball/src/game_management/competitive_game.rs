use frontbox_core::prelude::*;

use crate::ball_management::BallManagerExt;
use crate::*;

/// The game type registered unless `game_types` names others
pub const STANDARD_GAME_TYPE: &str = "Standard";

/// How long the music takes to fade out when the game pauses
#[cfg(feature = "sound")]
const MUSIC_PAUSE_FADE: Duration = Duration::from_millis(300);

static PLAYER_GROUP_NAMES: [&str; 6] = [
  "player1", "player2", "player3", "player4", "player5", "player6",
];
static TEAM_GROUP_NAMES: [&str; 6] = ["team1", "team2", "team3", "team4", "team5", "team6"];

/// CompetitiveGame runs a game of players taking turns, each playing for themselves or on a team
///
///   1. Systems are organized by team, so that each team has its own set of systems (modes, progress) that are active
///      only during its players' turns. A player who plays for themselves is a team of one.
///   2. Who is up: the next player in order, or the same one again on an extra ball
///   3. Starting and ending the game
///
/// ## Teams
/// A game type says how many teams its players are dealt into (`GameType::teams`), in the order they join: with 2,
/// players 1 and 3 play against 2 and 4, and with 1 everyone plays together. Or player 1 plays alone against everyone
/// else (`GameType::first_player_alone`). Turns go in player order whatever the teams. Each player still has their own turns
/// and extra balls. Teammates share a score and one copy of the team systems, so one picks up a mode where another
/// left it. A game type that names no teams puts each player on a team of their own.
///
/// What a player shouldn't share with their teammates goes in `player_systems`, which each player gets their own copy
/// of, active during their turns. `tilt_bob` puts a `TiltSystem` there, so tilt warnings are a player's own.
///
/// It spawns two children that do the rest: a `TurnSystem`, which runs each turn, and a `ScoreSystem`, which keeps the
/// scores. The `ScoreSystem` is public, so every system finds it.
///
/// ## Outputs
/// When the first player is added, the game starts:
/// - Routine: `GameStarting` - Started at the root. The first turn begins on its `RoutineCompleted`, and players can
///   still be added while it runs.
///
/// For each turn, the groups of the player who is up and of their team are activated and the `TurnSystem` is started,
/// so only their systems take part in the turn's routines (`TurnStarting`, `BallDraining`, `TurnEnding`). See `TurnSystem` for what
/// a turn goes through. A tilt (`tilt`) ends it at once, with `TurnEndReason::Tilted`.
///
/// On `TurnCompleted` the turn advances: to the same player, if they have an extra ball to use
/// (`TurnStartReason::ExtraBall`), otherwise to the next player.
///
/// Once the last turn has completed, or the game is quit (`quit_game`, also on a slam tilt), play is over:
/// - Routine: `GameEnding` - Started at the root. The game stays started while it runs, so its participants
///   (high-score entry, say) can take their time without a new game starting.
/// The game ends on `GameEnding`'s `RoutineCompleted`: the team and player groups are despawned and the states reset before
/// anyone else hears it, so systems that only run outside a game hear it too.
///
/// ## Game types
/// It registers the game types it runs to `GameSelectSystem`, which starts a game by adding the first player:
/// "Standard" unless `game_types` names others.
///
/// ## States
/// Machine-wide, so every system reads them:
/// - `GamePhase` - Starting while `GameStarting` runs, then Active until play is over, then Ending while `GameEnding`
///   runs.
/// - `TurnPhase` - Set by its `TurnSystem`: the current turn's Starting, Active, and Ending.
///
/// ## Requires
/// - A `GameSelectSystem` and a `BallManager` at the root
pub struct CompetitiveGame {
  /// What each team gets a copy of, in a group of its own
  team_template: Vec<ChildSystemContainer>,
  /// What each player gets a copy of, in a group of their own
  player_template: Vec<ChildSystemContainer>,
  max_players: u8,
  /// Handed to the `TurnSystem` as it's spawned
  ball_in_play_switches: SwitchQ,
  /// The game types this runs, registered to `GameSelectSystem`
  game_types: Vec<GameType>,
  /// The points given in place of an extra ball past the limit. `None` gives nothing.
  extra_ball_points: Option<&'static Config<u32>>,
  session: Option<GameSession>,
  /// The id of each team's `Group`, a child of this system, by team index
  team_groups: Vec<u64>,
  /// The id of each player's `Group`, a child of this system, by player index. `None` with no player systems.
  player_groups: Vec<Option<u64>>,
  handle: SystemHandle,
  /// The phase of the game. Kept here as well as set as a state, since a state reads as its old value until the run
  /// loop gets to it. Turns only move on while it's `Active`.
  game_phase: GamePhase,
}

impl CompetitiveGame {
  /// `team_systems` is what each team gets a copy of: the game's modes and progress. Where everyone plays for
  /// themselves, that's a copy per player.
  pub fn new(
    max_players: u8,
    team_systems: Vec<ChildSystemContainer>,
    ball_in_play_switches: SwitchQ,
  ) -> Self {
    assert!(
      (1..=PLAYER_GROUP_NAMES.len()).contains(&(max_players as usize)),
      "max_players must be between 1 and {}, but was {max_players}",
      PLAYER_GROUP_NAMES.len()
    );
    Self {
      team_template: team_systems,
      player_template: Vec::new(),
      max_players,
      ball_in_play_switches,
      game_types: vec![GameType::new(STANDARD_GAME_TYPE)],
      extra_ball_points: None,
      session: None,
      team_groups: Vec::new(),
      player_groups: Vec::new(),
      handle: SystemHandle::default(),
      game_phase: GamePhase::None,
    }
  }

  /// The machine's tilt bob. Each player gets a `TiltSystem` reading it, which warns them on a swing and tilts them
  /// once they're out of warnings.
  pub fn tilt_bob(mut self, bob: impl Into<SwitchQ>) -> Self {
    self.player_template.push(TiltSystem::new(bob).into());
    self
  }

  /// Systems each player gets their own copy of, active during their turns, for what teammates shouldn't share.
  /// They're in a group beside the team's, so they and the team's systems don't find each other by a lookup.
  pub fn player_systems(mut self, systems: Vec<ChildSystemContainer>) -> Self {
    self.player_template.extend(systems);
    self
  }

  /// The game types this runs, in place of "Standard": a name, or a `GameType` for one with teams. `GameSelectSystem`
  /// selects one by name, and its default must be among them.
  ///
  /// ```rust,ignore
  /// .game_types([
  ///   "Standard".into(),
  ///   GameType::new("Co-op").teams(1),
  ///   GameType::new("1v3").first_player_alone(),
  ///   GameType::new("2v2").teams(2),
  /// ])
  /// ```
  pub fn game_types(mut self, game_types: impl IntoIterator<Item = impl Into<GameType>>) -> Self {
    self.game_types = game_types.into_iter().map(Into::into).collect();
    self
  }

  /// Points given in place of an extra ball once the player is at the `MAX_EXTRA_BALLS` limit, so a `MAX_EXTRA_BALLS`
  /// of 0 gives points instead of extra balls. The game declares the config, since what an extra ball is worth
  /// depends on its scoring, and adds it to its menu. Without one, nothing is given past the limit.
  ///
  /// ```rust,ignore
  /// pub static EXTRA_BALL_POINTS: LazyLock<Config<u32>> = LazyLock::new(|| {
  ///   Config::new(
  ///     "Extra Ball Points",
  ///     "Points given in place of an extra ball past the Max Extra Balls limit (0 for none)",
  ///     10_000_000,
  ///     Ranges::u32(0, 50_000_000).step(500_000),
  ///   )
  ///   .key("extra_ball_points")
  /// });
  ///
  /// CompetitiveGame::new(4, team_systems, switches).extra_ball_points(&EXTRA_BALL_POINTS)
  /// ```
  pub fn extra_ball_points(mut self, points: &'static Config<u32>) -> Self {
    self.extra_ball_points = Some(points);
    self
  }

  /// Activates or deactivates the groups of the player who is up and of their team
  fn set_groups_active(&self, active: bool, ctx: &ServiceContext) {
    let Some(session) = &self.session else {
      return;
    };
    let ctx = &ctx.for_system(self.handle);
    let team = session
      .current_team()
      .and_then(|team| self.team_groups.get(team as usize).copied());
    let player = self.player_group(session.current_player());
    for group in team.into_iter().chain(player) {
      if active {
        ctx.systems.activate(group);
      } else {
        ctx.systems.deactivate(group);
      }
    }
  }

  fn start_game(&mut self, ctx: &ServiceContext) {
    let sys_ctx = ctx.for_system(self.handle);
    log::info!(target: "frontbox::game_manager", "Starting game with max players: {}", self.max_players);
    // the game type selected for this game says how its players are dealt into teams
    let SelectedGameType(selected) = sys_ctx.states.get::<SelectedGameType>();
    let layout = self
      .game_type(selected)
      .map_or(TeamLayout::Separate, GameType::layout);
    self.session = Some(GameSession::new(self.max_players, layout));
    self.publish_session(ctx);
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

  /// Whoever is up plays a turn: their groups go active, and the `TurnSystem` runs it
  fn start_turn(&mut self, reason: TurnStartReason, ctx: &ServiceContext) {
    self.set_groups_active(true, ctx);
    let ctx = &ctx.for_system(self.handle);
    let session = self.session.as_ref().unwrap();
    let player = session.current_player();

    ctx.metrics.set_player(player);
    ctx.metrics.inc(&metrics::TURNS_PLAYED);

    let team = session.current_team().unwrap_or(0);
    ctx
      .systems
      .with::<ScoreSystem, _>(|score| score.set_team_up(team));
    let turn = Turn {
      player,
      team,
      number: session.current_player_turn(),
      reason,
    };
    // the groups are active by now, so their systems are the participants in the turn's routines
    ctx
      .systems
      .with::<TurnSystem, _>(|turns| turns.start(turn, ctx.into()));
  }

  /// The game type of this one's named `name`
  fn game_type(&self, name: &str) -> Option<&GameType> {
    self
      .game_types
      .iter()
      .find(|game_type| game_type.name == name)
  }

  fn set_game_phase(&mut self, game_phase: GamePhase, ctx: &ServiceContext) {
    self.game_phase = game_phase;
    ctx.for_system(self.handle).states.set(game_phase);
  }

  /// Sets the [`GameSession`] state to the game's session, or an empty one with no game. Called after anything that
  /// changes it.
  fn publish_session(&self, ctx: &ServiceContext) {
    let session = self.session.clone().unwrap_or_default();
    ctx.for_system(self.handle).states.set(session);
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
    let Some(session) = &mut self.session else {
      log::error!(target: "frontbox::game_manager", "Game state should have been initialized when starting the game");
      return;
    };

    let player = session.current_player();
    if session.use_extra_ball(player) {
      let remaining = session.extra_balls(player);
      self.publish_session(ctx);
      log::info!(target: "frontbox::game_manager", "Using an extra ball, {} unused", remaining);
      ctx.metrics.inc(&metrics::EXTRA_BALLS);
      ctx.metrics.flush();
      ctx
        .for_system(self.handle)
        .emit(ExtraBallUsed { player, remaining });
      // their groups stay active, as they're up again
      self.start_turn(TurnStartReason::ExtraBall, ctx);
      return;
    }

    self.set_groups_active(false, ctx);
    ctx.metrics.flush();

    // increment the previous player's turn before advancing to next player/turn
    let session = self.session.as_mut().unwrap();
    session.increment_current_player_turn();
    session.advance_turn();
    let (player, turn) = (session.current_player(), session.current_player_turn());
    self.publish_session(ctx);

    // Verify we haven't gone over the turn limit
    if turn >= max_turn_count {
      self.start_game_ending(GameEndReason::Completed, ctx);
      return;
    }

    log::info!(
      target: "frontbox::game_manager",
      "Advancing turn (player: {}, turn: {})",
      player,
      turn
    );

    self.start_turn(TurnStartReason::Ordered, ctx);
  }

  /// Play is over. The game stays started until `GameEnding` completes.
  fn start_game_ending(&mut self, reason: GameEndReason, ctx: &ServiceContext) {
    log::info!(target: "frontbox::game_manager", "Game ending ({:?})", reason);
    self.set_game_phase(GamePhase::Ending, ctx);
    self.cancel_ejects(ctx);

    if reason == GameEndReason::Completed {
      ctx.metrics.inc(&metrics::GAMES_PLAYED);
    }
    let scores = self.scores(ctx);
    for (player, score) in scores.iter().enumerate() {
      ctx
        .metrics
        .record_for_player(&metrics::FINAL_SCORE, player as u8, score.score);
    }
    ctx.metrics.end_game();

    ctx
      .for_system(self.handle)
      .routines
      .start(GameEnding { scores, reason });
  }

  /// `GameEnding` completed: the game is over. `GameSelectSystem` waits for any balls still in play.
  fn end_game(&mut self, ctx: &ServiceContext) {
    log::info!(target: "frontbox::game_manager", "Game ended");
    let sys_ctx = &ctx.for_system(self.handle);
    let groups = self.team_groups.drain(..);
    for group in groups.chain(self.player_groups.drain(..).flatten()) {
      sys_ctx.systems.despawn(group);
    }
    self.session = None;
    self.publish_session(ctx);
    sys_ctx
      .systems
      .with::<ScoreSystem, _>(|score| score.reset(ctx));
    self.set_game_phase(GamePhase::None, ctx);
    sys_ctx
      .systems
      .with::<TurnSystem, _>(|turns| turns.clear(ctx));
    sys_ctx.slots.release::<MachineProgram>();
  }

  /// Each player's score, in player order: their team's
  fn scores(&self, ctx: &ServiceContext) -> Vec<PlayerScore> {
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
      .map(|player| PlayerScore {
        team: player.team,
        score: team_scores.get(player.team as usize).copied().unwrap_or(0),
      })
      .collect()
  }
}

impl System for CompetitiveGame {
  fn requires(requires: &mut Requires<Self>) {
    requires.system::<ScoreSystem>();
  }

  fn description() -> Option<&'static str> {
    Some("Runs a game where players take turns, each with their own score and balls")
  }

  fn provides(provides: &mut Provides<Self>) {
    provides.add::<dyn GameManager>(|s| s);
  }

  /// A game stops, with its turns and players, while something else (the operator menu) has taken the
  /// `MachineProgram` slot from it, and picks up again when it's given back
  fn is_active(&self, ctx: &SystemContext) -> bool {
    !self.is_game_started() || ctx.slots.holds::<MachineProgram>()
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
    ctx
      .systems
      .spawn(TurnSystem::new(self.ball_in_play_switches.clone()));
    // public, as systems all over the app score
    ctx.systems.spawn_public(ScoreSystem::new());
  }

  fn on_deactivate(&mut self, ctx: &SystemContext) {
    // only a started game goes inactive, when the slot is taken from it
    ctx.states.set(GamePhase::Paused);
    #[cfg(feature = "sound")]
    if let Some(mut sound) = ctx.systems.get::<frontbox_sound::SoundSystem>() {
      sound.pause_music(MUSIC_PAUSE_FADE);
    }
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    ctx.states.set(self.game_phase);
    #[cfg(feature = "sound")]
    if let Some(mut sound) = ctx.systems.get::<frontbox_sound::SoundSystem>() {
      sound.resume_music();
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
      // `Paused` is only published, never kept: the game hears no events while paused
      GamePhase::None | GamePhase::Paused => {}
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
      // the game is what the machine is doing until it's over
      if let Err(held) = ctx.for_system(self.handle).slots.claim::<MachineProgram>() {
        log::warn!(target: "frontbox::game_manager", "{} is running, so no game can start", held.holder.name);
        return false;
      }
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

    let (team_count, player_count) = (session.team_count(), session.player_count());
    let team = session.player(player).map_or(0, |p| p.team);
    self.publish_session(ctx);

    // each group is only active during its players' turns
    let svc_ctx = ctx.for_system(self.handle);
    if team as usize >= self.team_groups.len() {
      // the first player on a team: a copy of the team template, which those who join the team later share
      let group = svc_ctx.systems.spawn(
        Group::new(TEAM_GROUP_NAMES[team as usize], self.team_template.to_vec())
          .described("One team's systems (modes, ball save), active during its players' turns"),
      );
      svc_ctx.systems.deactivate(group);
      self.team_groups.push(group);
    }
    let player_group = (!self.player_template.is_empty()).then(|| {
      let group = svc_ctx.systems.spawn(
        Group::new(
          PLAYER_GROUP_NAMES[player as usize],
          self.player_template.to_vec(),
        )
        .described("One player's own systems (tilt), active during their turns"),
      );
      svc_ctx.systems.deactivate(group);
      group
    });
    self.player_groups.push(player_group);
    svc_ctx
      .systems
      .with::<ScoreSystem, _>(|score| score.set_team_count(team_count, ctx));
    svc_ctx.emit(PlayerAdded {
      player,
      team,
      player_count,
    });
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
    if self.session.is_none() {
      return;
    }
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
      // the turn is over without a TurnEnding; its groups' systems stop as they deactivate
      ctx
        .systems
        .with::<TurnSystem, _>(|turns| turns.abort(ctx.into()));
      self.set_groups_active(false, ctx.into());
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
    let Some(session) = &self.session else {
      return;
    };
    let (player, team) = (
      session.current_player(),
      session.current_team().unwrap_or(0),
    );

    log::info!(target: "frontbox::game_manager", "Player {} tilted", player + 1);
    ctx.metrics.inc(&metrics::TILTS);
    ctx.systems.with::<ScoreSystem, _>(ScoreSystem::set_tilted);
    ctx.emit(PlayerTilted { player, team });
    ctx
      .systems
      .with::<TurnSystem, _>(|turns| turns.end(TurnEndReason::Tilted, ctx.into()));
  }

  fn session(&self) -> Option<&GameSession> {
    self.session.as_ref()
  }

  fn team_group(&self, team: u8) -> Option<u64> {
    self.team_groups.get(team as usize).copied()
  }

  fn game_types(&self) -> &[GameType] {
    &self.game_types
  }

  fn team_layout(&self, game_type: &str) -> Option<Vec<u8>> {
    let layout = self.game_type(game_type)?.layout();
    Some(
      (0..self.max_players)
        .map(|player| layout.team_of(player))
        .collect(),
    )
  }

  fn player_group(&self, player: u8) -> Option<u64> {
    self.player_groups.get(player as usize).copied().flatten()
  }

  fn grant_extra_ball(&mut self, ctx: &ServiceContext) -> ExtraBallAward {
    if self.game_phase != GamePhase::Active {
      log::warn!(target: "frontbox::game_manager", "An extra ball can only be granted during play, ignored");
      return ExtraBallAward::Nothing;
    }
    let Some(session) = &mut self.session else {
      return ExtraBallAward::Nothing;
    };

    let player = session.current_player();
    let max = ctx.config.get(&configs::MAX_EXTRA_BALLS);
    if session.extra_balls_granted(player) >= max {
      let points = self
        .extra_ball_points
        .map_or(0, |config| ctx.config.get(config) as u64);
      if points == 0 {
        log::info!(target: "frontbox::game_manager", "Extra ball limit of {} reached, not granted", max);
        return ExtraBallAward::Nothing;
      }
      log::info!(target: "frontbox::game_manager", "Extra ball limit of {} reached, {} points instead", max, points);
      let ctx = &ctx.for_system(self.handle);
      ctx
        .systems
        .with::<ScoreSystem, _>(|score| score.add_points(points, ctx.into()));
      return ExtraBallAward::Points(points);
    }

    session.grant_extra_ball(player);
    let count = session.extra_balls(player);
    self.publish_session(ctx);
    log::info!(target: "frontbox::game_manager", "Extra ball granted, {} unused", count);
    ctx
      .for_system(self.handle)
      .emit(ExtraBallGranted { player, count });
    ExtraBallAward::ExtraBall
  }
}

/// A game type a `CompetitiveGame` runs: its name, as `GameSelectSystem` and the menu know it, how its players are dealt
/// into teams, and a line about it for the menu. A name alone (`"Standard".into()`) is one where everyone plays for
/// themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameType {
  pub name: &'static str,
  layout: TeamLayout,
  /// A line about it for the menu to show under its name
  pub description: Option<&'static str>,
}

impl GameType {
  /// A game type where each player plays for themselves
  pub fn new(name: &'static str) -> Self {
    Self {
      name,
      layout: TeamLayout::Separate,
      description: None,
    }
  }

  /// The players are dealt into `count` teams, in the order they join: 1 has everyone play together, and 2 has
  /// players 1 and 3 play against 2 and 4
  pub fn teams(mut self, count: u8) -> Self {
    assert!(count >= 1, "a game type needs at least one team");
    self.layout = TeamLayout::InTurn(count);
    self
  }

  /// Player 1 plays alone against a team of everyone else: 1v1, 1v2 or 1v3
  pub fn first_player_alone(mut self) -> Self {
    self.layout = TeamLayout::FirstAlone;
    self
  }

  /// Which team each player is on
  pub fn layout(&self) -> TeamLayout {
    self.layout
  }

  /// A line about it for the menu to show under its name, such as "Everyone on one team"
  pub fn description(mut self, description: &'static str) -> Self {
    self.description = Some(description);
    self
  }
}

impl From<&'static str> for GameType {
  fn from(name: &'static str) -> Self {
    Self::new(name)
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
      let (player, team, turn) = (
        state.current_player(),
        state.current_team().unwrap(),
        state.current_player_turn(),
      );
      self.turn_event(done(
        TurnStarting {
          player,
          team,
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
      self.game.scores(&self.ctx.svc_ctx())[0].score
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
        .map(|t| (t.player, t.turn, t.reason))
        .collect()
    }
  }

  #[test]
  fn an_extra_ball_starts_another_turn_for_the_same_player() {
    let mut f = Fixture::playing(1);
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::ExtraBall
    );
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
      .map(|e| (e.player, e.count))
      .collect();
    let used: Vec<_> = events
      .iter()
      .filter_map(|e| e.event.downcast_ref::<ExtraBallUsed>())
      .map(|e| (e.player, e.remaining))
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
  fn the_tilt_bob_gives_each_player_a_tilt_system_of_their_own() {
    let game =
      CompetitiveGame::new(2, Vec::new(), SwitchQ::names([])).tilt_bob(SwitchQ::name("tilt_bob"));
    assert_eq!(game.player_template.len(), 1);
    assert!(game.team_template.is_empty());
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
        player: 0,
        team: 0,
        turn: 0,
        count: 1,
        in_play: 0,
      },
      RoutineCompletion::AllSteps,
    ));
    assert_eq!(f.turn_endings(), vec![TurnEndReason::Drained]);

    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::ExtraBall
    );
    f.play_out_turn();
    assert!(f.game_endings().is_empty());
    assert_eq!(f.game.session().unwrap().extra_balls(0), 0);
  }

  #[test]
  fn extra_balls_are_limited_per_game() {
    let mut f = Fixture::playing(3);
    f.ctx.svc_ctx().config.set(&configs::MAX_EXTRA_BALLS, 1);
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::ExtraBall
    );
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::Nothing
    );
    assert_eq!(f.game.session().unwrap().extra_balls(0), 1);

    f.play_out_turn();
    f.serve();
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::Nothing,
      "using one doesn't make room for another"
    );
  }

  static EXTRA_BALL_POINTS: std::sync::LazyLock<Config<u32>> = std::sync::LazyLock::new(|| {
    Config::new("Extra Ball Points", "", 1_000, Ranges::u32(0, 10_000))
      .key("test_extra_ball_points")
  });

  #[test]
  fn points_are_given_in_place_of_an_extra_ball_past_the_limit() {
    let mut f = Fixture::playing(3);
    f.game = f.game.extra_ball_points(&EXTRA_BALL_POINTS);
    f.ctx.svc_ctx().config.set(&configs::MAX_EXTRA_BALLS, 1);
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::ExtraBall
    );
    assert_eq!(f.score(), 0);

    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::Points(1_000)
    );
    assert_eq!(f.score(), 1_000);
    assert_eq!(f.game.session().unwrap().extra_balls(0), 1);
  }

  #[test]
  fn a_limit_of_zero_gives_points_instead_of_extra_balls() {
    let mut f = Fixture::playing(1);
    f.game = f.game.extra_ball_points(&EXTRA_BALL_POINTS);
    f.ctx.svc_ctx().config.set(&configs::MAX_EXTRA_BALLS, 0);
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::Points(1_000)
    );
    assert_eq!(f.score(), 1_000);

    f.play_out_turn();
    assert_eq!(f.game_endings().len(), 1, "no extra ball to play");
  }

  #[test]
  fn no_points_are_given_when_set_to_zero() {
    let mut f = Fixture::playing(1);
    f.game = f.game.extra_ball_points(&EXTRA_BALL_POINTS);
    f.ctx.svc_ctx().config.set(&configs::MAX_EXTRA_BALLS, 0);
    f.ctx.svc_ctx().config.set(&*EXTRA_BALL_POINTS, 0);
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::Nothing
    );
    assert_eq!(f.score(), 0);
  }

  #[test]
  fn extra_balls_cannot_be_granted_before_the_first_turn() {
    let mut f = Fixture::starting(1, 3);
    assert_eq!(
      f.game.grant_extra_ball(&f.ctx.svc_ctx()),
      ExtraBallAward::Nothing
    );
  }

  #[test]
  fn the_last_turn_starts_game_ending() {
    let mut f = Fixture::playing(1);
    f.add_points(100);
    f.play_out_turn();

    let endings = f.game_endings();
    assert_eq!(endings.len(), 1);
    assert_eq!(endings[0].reason, GameEndReason::Completed);
    assert_eq!(
      endings[0].scores,
      vec![PlayerScore {
        team: 0,
        score: 100
      }]
    );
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

    assert_eq!(
      f.game_endings()[0].scores,
      vec![
        PlayerScore {
          team: 0,
          score: 100
        },
        PlayerScore { team: 1, score: 30 }
      ]
    );
  }

  #[test]
  fn player_added_says_who_joined_their_team_and_the_count() {
    let mut f = Fixture::starting(2, 1);
    f.ctx.events_emitted();
    f.game.add_player(&f.ctx.svc_ctx());

    let added: Vec<_> = f
      .ctx
      .events_emitted()
      .iter()
      .filter_map(|e| e.event.downcast_ref::<PlayerAdded>())
      .map(|e| (e.player, e.team, e.player_count))
      .collect();
    assert_eq!(added, vec![(1, 1, 2)]);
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
      scores: vec![PlayerScore {
        team: 0,
        score: 100,
      }],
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
      .map(|e| e.player)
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
