//! A game played in teams on virtual hardware: teammates share a score and their team's systems, and each player
//! keeps their own turns.

use std::sync::LazyLock;
use std::time::Duration;

use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_pinball::*;

const TROUGH: [&str; 3] = ["trough_1", "trough_2", "trough_3"];
const EJECT: &str = "trough_eject";
const PLUNGE: &str = "plunge";
const START: &str = "start";
const TARGET: &str = "target";
const TILT_BOB: &str = "tilt_bob";

const STANDARD: &str = "Standard";
const TEAMS: &str = "Teams";
const CO_OP: &str = "Co-op";

static TROUGH_SWITCHES: LazyLock<Vec<SwitchDefinition>> = LazyLock::new(|| {
  TROUGH
    .iter()
    .map(|name| TroughSystem::switch_definition(name).build())
    .collect()
});
static PLUNGE_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| PlungeLaneSystem::switch_definition(PLUNGE).build());
static START_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(START).build());
static TARGET_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(TARGET).build());
static TILT_BOB_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(TILT_BOB).build());
static EJECT_COIL: LazyLock<DriverDefinition> =
  LazyLock::new(|| TroughSystem::eject_coil_definition(EJECT).build());

/// A mode as a game would write one: each hit of the target is worth 10 more than the last
#[derive(Clone, Default)]
struct TargetMode {
  hits: u64,
}

impl System for TargetMode {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>()
      && switch.name == TARGET
    {
      self.hits += 1;
      ctx.add_points(self.hits * 10);
    }
  }
}

/// A four-player machine with the game type selected, a game of one turn each
fn start(game_type: &'static str) -> Game {
  let mut board = IoBoard::custom(16, 8, DriverVoltage::High)
    .wire_switch(3, &PLUNGE_SWITCH)
    .wire_switch(4, &START_SWITCH)
    .wire_switch(5, &TARGET_SWITCH)
    .wire_switch(6, &TILT_BOB_SWITCH)
    .wire_driver(0, &EJECT_COIL);
  for (pin, switch) in TROUGH_SWITCHES.iter().enumerate() {
    board = board.wire_switch(pin as u16, switch);
  }
  let mut app = App::new(BootConfig {
    io_network: IoNetwork::new(vec![board]),
    config_path: None,
    metrics_path: None,
    content_path: None,
    ..BootConfig::default()
  });
  app
    .system(
      StandardBallManager::builder(TROUGH, EJECT)
        .plunge_lane(PLUNGE)
        .build(),
    )
    .system(MachineCoordinator::new(game_type))
    .system(
      CompetitiveGame::new(4, vec![TargetMode::default().into()], SwitchQ::name(TARGET))
        .tilt_bob(SwitchQ::name(TILT_BOB))
        .game_types([
          STANDARD.into(),
          GameType::new(TEAMS).teams(2),
          GameType::new(CO_OP).teams(1),
        ]),
    )
    .system(CreditsSystem::new(SwitchQ::name(START)));

  let mut scenario = Scenario::new(app).closed(TROUGH.iter().copied()).start();
  scenario.act(|ctx| ctx.config.set(&configs::TURN_COUNT, 1));
  Game {
    scenario,
    in_trough: TROUGH.len(),
  }
}

struct Game {
  scenario: Scenario,
  in_trough: usize,
}

impl Game {
  fn add_players(&mut self, count: u8) {
    for _ in 0..count {
      self.scenario.hit_switch(START);
    }
  }

  /// The ball the trough ejected rolls into the plunge lane and is plunged
  fn serve(&mut self) {
    self.in_trough -= 1;
    self.scenario.open_switch(TROUGH[self.in_trough]);
    self.scenario.close_switch(PLUNGE);
    self.scenario.advance(ms(400)); // the trough settles
    self.scenario.open_switch(PLUNGE);
    self.scenario.advance(ms(1100)); // past the lane's re-enter timeout
  }

  fn drain(&mut self) {
    self.scenario.close_switch(TROUGH[self.in_trough]);
    self.in_trough += 1;
    self.scenario.advance(ms(400)); // the trough settles
  }

  /// Whoever is up plays their ball, hitting the target `hits` times before it drains
  fn play_turn(&mut self, hits: u8) {
    self.serve();
    for _ in 0..hits {
      self.scenario.hit_switch(TARGET);
    }
    self.drain();
  }

  /// How many times a team's copy of the mode has seen the target hit
  fn team_hits(&mut self, team: u8) -> Option<u64> {
    self.scenario.act(move |ctx| {
      let group = ctx.game_manager()?.team_group(team)?;
      Some(ctx.systems.get_in::<TargetMode>(group)?.hits)
    })
  }
}

fn ms(ms: u64) -> Duration {
  Duration::from_millis(ms)
}

#[test]
fn a_teammate_picks_up_the_mode_where_the_other_left_it() {
  let mut g = start(TEAMS);
  let turns = g
    .scenario
    .record(|e: &RoutineStarted<TurnStarting>| (e.routine.player, e.routine.team));
  let points = g
    .scenario
    .record(|e: &PointsAdded| (e.team, e.points_received, e.total_points));
  let endings = g
    .scenario
    .record(|e: &RoutineStarted<GameEnding>| e.routine.scores.clone());
  g.add_players(4);

  // player 1 hits the target twice, for 10 and then 20
  g.play_turn(2);
  assert_eq!(g.team_hits(0), Some(2));
  // player 2 is on the other team, whose mode hasn't been hit
  assert_eq!(g.team_hits(1), Some(0));
  g.play_turn(1);
  // player 3 is on player 1's team: their first hit is the mode's third
  g.play_turn(1);
  assert_eq!(g.team_hits(0), Some(3));
  g.play_turn(0);

  assert_eq!(turns.take(), [(0, 0), (1, 1), (2, 0), (3, 1)]);
  assert_eq!(
    points.take(),
    [(0, 10, 10), (0, 20, 30), (1, 10, 10), (0, 30, 60)]
  );
  // each player's score is their team's
  let score = |team, score| PlayerScore { team, score };
  assert_eq!(
    endings.take(),
    [vec![score(0, 60), score(1, 10), score(0, 60), score(1, 10)]]
  );
}

#[test]
fn everyone_plays_together_in_a_game_of_one_team() {
  let mut g = start(CO_OP);
  let added = g
    .scenario
    .record(|e: &PlayerAdded| (e.player, e.team, e.player_count));
  g.add_players(3);
  assert_eq!(added.take(), [(0, 0, 1), (1, 0, 2), (2, 0, 3)]);

  g.play_turn(1);
  g.play_turn(1);
  let scores = g.scenario.act(|ctx| ctx.score_system().map(|s| s.scores()));
  assert_eq!(scores, Some(vec![30]));
}

#[test]
fn each_player_has_a_mode_and_a_score_of_their_own_in_a_standard_game() {
  let mut g = start(STANDARD);
  let points = g
    .scenario
    .record(|e: &PointsAdded| (e.team, e.points_received, e.total_points));
  g.add_players(2);
  g.play_turn(2);
  // player 2's mode hasn't seen player 1's hits
  g.play_turn(1);

  assert_eq!(points.take(), [(0, 10, 10), (0, 20, 30), (1, 10, 10)]);
}

#[test]
fn a_teammates_tilt_warnings_are_their_own() {
  let mut g = start(CO_OP);
  let warnings = g.scenario.record(|e: &TiltWarned| e.remaining);
  g.add_players(2);

  // player 1 swings the bob once, and drains
  g.serve();
  g.scenario.advance(ms(1100));
  g.scenario.hit_switch(TILT_BOB);
  g.drain();
  // player 2 starts with none against them
  g.serve();
  g.scenario.advance(ms(1100));
  g.scenario.hit_switch(TILT_BOB);

  let warnings = warnings.take();
  assert_eq!(warnings.len(), 2);
  assert_eq!(warnings[0], warnings[1]);
}
