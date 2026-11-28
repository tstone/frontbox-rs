//! The machine coordinator on virtual hardware: game types selected and started, utilities, and what the rest of
//! the machine reads of it

use std::sync::LazyLock;

use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_pinball::*;

// The machine: a two-ball trough and a start button. Its game manager runs two game types, and it has a jukebox.

const TROUGH: [&str; 2] = ["trough_1", "trough_2"];
const EJECT: &str = "trough_eject";
const START: &str = "start";

const STANDARD: &str = "Standard";
const DOUBLES: &str = "Doubles";
const JUKEBOX: &str = "Jukebox";

static TROUGH_SWITCHES: LazyLock<Vec<SwitchDefinition>> = LazyLock::new(|| {
  TROUGH
    .iter()
    .map(|name| TroughSystem::switch_definition(name).build())
    .collect()
});
static START_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(START).build());
static EJECT_COIL: LazyLock<DriverDefinition> =
  LazyLock::new(|| TroughSystem::eject_coil_definition(EJECT).build());

fn start() -> Scenario {
  let mut board = IoBoard::custom(16, 8, DriverVoltage::High)
    .wire_switch(4, &START_SWITCH)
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
    .system(StandardBallManager::builder(TROUGH, EJECT).build())
    .system(MachineCoordinator::new(STANDARD))
    .system(CompetitiveGame::new(2, vec![], SwitchQ::name(START)).game_types([STANDARD, DOUBLES]))
    .system(Jukebox)
    .system(CreditsSystem::new(SwitchQ::name(START)));
  Scenario::new(app).closed(TROUGH).start()
}

/// Plays while it's the utility that's running, until it's told to stop
struct Jukebox;

#[derive(serde::Serialize, Event)]
struct JukeboxStopped;

#[derive(serde::Serialize, Event)]
struct SongPlayed;

#[derive(serde::Serialize, Event)]
struct SongRequested;

impl System for Jukebox {
  fn on_spawn(&mut self, ctx: &SystemContext) {
    ctx.register_activity(Activity::Utility(JUKEBOX));
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.get::<MachineActivity>().is_utility(JUKEBOX)
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<SongRequested>() {
      ctx.emit(SongPlayed);
    } else if event.is::<JukeboxStopped>() {
      ctx.end_utility();
    }
  }
}

fn select(s: &mut Scenario, name: &str) -> bool {
  s.act(|ctx| ctx.select_activity(name))
}

fn activity(s: &mut Scenario) -> MachineActivity {
  s.act(|ctx| ctx.states.get::<MachineActivity>())
}

fn player_count(s: &mut Scenario) -> u8 {
  s.act(|ctx| {
    ctx
      .game_manager()
      .and_then(|game| Some(game.session()?.player_count()))
      .unwrap_or(0)
  })
}

#[test]
fn the_default_game_type_is_selected_at_boot_and_nothing_runs() {
  let mut s = start();
  assert_eq!(
    activity(&mut s),
    MachineActivity {
      selected: STANDARD,
      running: None
    }
  );
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}

#[test]
fn every_registered_activity_is_known() {
  let mut s = start();
  let activities: Vec<Activity> = s.act(|ctx| {
    ctx
      .systems
      .expect::<MachineCoordinator>()
      .activities()
      .collect()
  });
  assert_eq!(
    activities,
    [
      Activity::Game(STANDARD),
      Activity::Game(DOUBLES),
      Activity::Utility(JUKEBOX)
    ]
  );
}

#[test]
fn a_start_press_starts_a_game_of_the_selected_type() {
  let mut s = start();
  s.hit_switch(START);
  assert_eq!(activity(&mut s).running, Some(Activity::Game(STANDARD)));
  assert_eq!(player_count(&mut s), 1);
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Active)));
}

#[test]
fn selecting_a_game_type_doesnt_start_it() {
  let mut s = start();
  assert!(select(&mut s, DOUBLES));
  assert_eq!(
    activity(&mut s),
    MachineActivity {
      selected: DOUBLES,
      running: None
    }
  );
  assert!(s.act(|ctx| ctx.states.is(GamePhase::None)));

  s.hit_switch(START);
  assert_eq!(activity(&mut s).running, Some(Activity::Game(DOUBLES)));
}

#[test]
fn more_players_join_the_running_game() {
  let mut s = start();
  s.hit_switch(START);
  s.hit_switch(START);
  assert_eq!(player_count(&mut s), 2);
  assert!(
    s.act(|ctx| ctx.states.is(PlayerEntry::Closed)),
    "the game is full"
  );
}

#[test]
fn nothing_runs_once_the_game_ends() {
  let mut s = start();
  s.hit_switch(START);

  s.act(|ctx| ctx.quit_game(GameEndReason::Quit));
  assert_eq!(activity(&mut s).running, None);
  assert!(s.act(|ctx| ctx.states.is(GamePhase::None)));
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}

#[test]
fn the_default_is_selected_again_after_a_game() {
  let mut s = start();
  select(&mut s, DOUBLES);
  s.hit_switch(START);
  s.act(|ctx| ctx.quit_game(GameEndReason::Quit));

  assert_eq!(activity(&mut s).selected, STANDARD);
  s.hit_switch(START);
  assert_eq!(activity(&mut s).running, Some(Activity::Game(STANDARD)));
}

#[test]
fn a_utility_runs_as_soon_as_its_selected() {
  let mut s = start();
  let songs = s.record(|_: &SongPlayed| ());
  s.emit(SongRequested);
  assert!(
    songs.take().is_empty(),
    "it isn't active until it's selected"
  );

  assert!(select(&mut s, JUKEBOX));
  assert_eq!(
    activity(&mut s),
    MachineActivity {
      selected: STANDARD,
      running: Some(Activity::Utility(JUKEBOX))
    }
  );
  s.emit(SongRequested);
  assert_eq!(songs.take().len(), 1);
}

#[test]
fn no_player_is_added_while_a_utility_runs() {
  let mut s = start();
  let added = s.record(|_: &PlayerAdded| ());
  select(&mut s, JUKEBOX);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Closed)));

  s.hit_switch(START);
  assert!(added.take().is_empty());
  assert!(s.act(|ctx| ctx.states.is(GamePhase::None)));

  // once it's over, the next press starts a game
  s.emit(JukeboxStopped);
  assert_eq!(activity(&mut s).running, None);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
  s.hit_switch(START);
  assert_eq!(added.take().len(), 1);
}

#[test]
fn only_the_system_running_a_utility_can_end_it() {
  let mut s = start();
  select(&mut s, JUKEBOX);

  // from the test's own system, which registered nothing
  s.act(|ctx| ctx.end_utility());
  assert_eq!(activity(&mut s).running, Some(Activity::Utility(JUKEBOX)));
}

#[test]
fn nothing_is_selected_while_an_activity_runs() {
  let mut s = start();
  s.hit_switch(START);

  assert!(!select(&mut s, DOUBLES));
  assert!(!select(&mut s, JUKEBOX));
  assert_eq!(
    activity(&mut s),
    MachineActivity {
      selected: STANDARD,
      running: Some(Activity::Game(STANDARD))
    }
  );
}

#[test]
fn an_activity_nothing_registered_isnt_selected() {
  let mut s = start();
  assert!(!select(&mut s, "Tournament"));
  assert_eq!(activity(&mut s).selected, STANDARD);
}
