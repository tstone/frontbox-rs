//! The operator menu on virtual hardware, with a game: opening it takes the `MachineProgram` slot from the game, which
//! stops until the menu gives it back

use std::sync::LazyLock;
use std::time::Duration;

use frontbox_core::machine::DriverTrigger;
use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_pinball::*;

// The machine: a two-ball trough, a start button, a sling, a coin door, and the four menu buttons on it

const TROUGH: [&str; 2] = ["trough_1", "trough_2"];
const EJECT: &str = "trough_eject";
const START: &str = "start";
/// The sling's switch and the coil it fires
const SLING: &str = "sling";
/// Closed while the door is shut
const DOOR: &str = "door";
const BACK: &str = "back";
const SELECT: &str = "select";
const INC: &str = "inc";
const DEC: &str = "dec";
/// Only used by the machine with a plunge lane
const PLUNGE: &str = "plunge";
/// Fired by a ball search
const POP: &str = "pop";

static TROUGH_SWITCHES: LazyLock<Vec<SwitchDefinition>> = LazyLock::new(|| {
  TROUGH
    .iter()
    .map(|name| TroughSystem::switch_definition(name).build())
    .collect()
});
static OTHER_SWITCHES: LazyLock<Vec<SwitchDefinition>> = LazyLock::new(|| {
  [START, SLING, DOOR, BACK, SELECT, INC, DEC]
    .iter()
    .map(|name| SwitchDefinition::new(name).build())
    .collect()
});
static EJECT_COIL: LazyLock<DriverDefinition> =
  LazyLock::new(|| TroughSystem::eject_coil_definition(EJECT).build());
static SLING_COIL: LazyLock<DriverDefinition> = LazyLock::new(|| {
  DriverDefinitionBuilder::new(SLING)
    .mode(
      DriverMode::pulse()
        .trigger_mode(DriverTriggerMode::Switch(SLING))
        .build(),
    )
    .build()
});
static PLUNGE_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| PlungeLaneSystem::switch_definition(PLUNGE).build());
static POP_COIL: LazyLock<DriverDefinition> = LazyLock::new(|| {
  DriverDefinitionBuilder::new(POP)
    .mode(DriverMode::pulse().build())
    .build()
});
static MENU: LazyLock<MenuSection> = LazyLock::new(|| {
  MenuSection::root()
    .section(MenuSection::new("Audio"))
    .action("Switch Test", |ctx| {
      ctx
        .systems
        .with::<SwitchTestSystem, _>(|test| test.start(ctx.into()));
    })
});

fn start() -> Scenario {
  boot(app(
    StandardBallManager::builder(TROUGH, EJECT).build(),
    vec![],
  ))
}

/// The machine with a plunge lane, a ball save, and a ball search that fires the pop
fn start_with_plunge_lane() -> Scenario {
  let mut app = app(
    StandardBallManager::builder(TROUGH, EJECT)
      .plunge_lane(PLUNGE)
      .build(),
    vec![BallSaveSystem::new().into()],
  );
  app
    .system(BallSearchSystem::new(SwitchQ::name(SLING)).coils(DriverQ::name(POP)))
    .routine::<BallDraining>(routine![BallSaveSystem]);
  boot(app)
}

fn boot(app: App) -> Scenario {
  Scenario::new(app)
    .closed(TROUGH.iter().copied().chain([DOOR]))
    .start()
}

fn app(ball_manager: StandardBallManager, team_systems: Vec<ChildSystemContainer>) -> App {
  let mut board = IoBoard::custom(16, 8, DriverVoltage::High)
    .wire_driver(0, &EJECT_COIL)
    .wire_driver(1, &SLING_COIL)
    .wire_driver(2, &POP_COIL);
  for (pin, switch) in TROUGH_SWITCHES
    .iter()
    .chain(OTHER_SWITCHES.iter())
    .chain([&*PLUNGE_SWITCH])
    .enumerate()
  {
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
    .system(ball_manager)
    .system(GameSelectSystem::new("Standard"))
    .system(CompetitiveGame::new(2, team_systems, SwitchQ::name(START)))
    .system(CreditsSystem::new(SwitchQ::name(START)))
    .system(PlayfieldDrivers::new(DriverQ::name(SLING)))
    .system(CoinDoorSystem::new(DOOR).menu_buttons(MenuButtonSwitches {
      back: BACK,
      select: SELECT,
      inc: INC,
      dec: DEC,
    }))
    .system(OperatorMenuSystem::new(&MENU))
    .system(SwitchTestSystem::new());
  app
}

/// The ball the trough ejected rolls up into the plunge lane
fn eject_into_lane(s: &mut Scenario) {
  s.open_switch(TROUGH[1]);
  s.close_switch(PLUNGE);
  s.advance(Duration::from_millis(400)); // the trough settles
}

/// The player plunges the ball in the lane, and it doesn't roll back
fn plunge(s: &mut Scenario) {
  s.open_switch(PLUNGE);
  s.advance(Duration::from_millis(1100)); // past the lane's re-enter timeout
}

/// The ball in play drains into the trough
fn drain(s: &mut Scenario) {
  s.close_switch(TROUGH[1]);
  s.advance(Duration::from_millis(400)); // the trough settles
}

/// The operator opens the door and the menu, which takes the slot from the game
fn pause(s: &mut Scenario) {
  s.open_switch(DOOR);
  s.hit_switch(SELECT);
}

fn ejects(s: &Scenario) -> u32 {
  s.hardware().driver(EJECT).unwrap().taps
}

fn pops(s: &Scenario) -> u32 {
  s.hardware().driver(POP).unwrap().taps
}

/// The type name of the system holding the slot, without its path
fn holder(s: &mut Scenario) -> Option<&'static str> {
  s.act(|ctx| ctx.slots.holder::<MachineProgram>())
    .map(|holder| holder.name.rsplit("::").next().unwrap())
}

fn sling_live(s: &Scenario) -> bool {
  matches!(
    s.hardware().driver(SLING).unwrap().trigger,
    DriverTrigger::Automatic { .. }
  )
}

fn game_manager_id(s: &mut Scenario) -> u64 {
  s.act(|ctx| ctx.slots.holder::<MachineProgram>())
    .unwrap()
    .id
}

#[test]
fn opening_the_door_leaves_the_game_running_until_the_menu_opens() {
  let mut s = start();
  s.hit_switch(START);
  s.open_switch(DOOR);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Active)));
  assert!(sling_live(&s));
}

#[test]
fn a_door_left_open_shows_the_warning_from_boot() {
  let app = app(StandardBallManager::builder(TROUGH, EJECT).build(), vec![]);
  let mut s = Scenario::new(app).closed(TROUGH).start();
  assert_eq!(menu_page(&mut s), Some(OperatorMenuPage::DoorOpen));
}

#[test]
fn the_menu_buttons_do_nothing_with_the_door_closed() {
  let mut s = start();
  s.hit_switch(SELECT);
  assert_eq!(menu_page(&mut s), None);
  assert_eq!(holder(&mut s), None);
}

#[test]
fn the_menu_pauses_the_game_and_closing_the_door_picks_it_up_again() {
  let mut s = start();
  s.hit_switch(START);
  let game = game_manager_id(&mut s);
  let deactivated = s.record(|event: &SystemDeactivated| event.id);
  let reactivated = s.record(|event: &SystemReactivated| event.id);

  s.open_switch(DOOR);
  s.hit_switch(SELECT);
  assert_eq!(holder(&mut s), Some("OperatorMenuSystem"));
  assert!(deactivated.take().contains(&game), "the game stopped");
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Paused)));
  assert!(s.act(|ctx| ctx.states.is(TurnPhase::Paused)));
  assert!(
    s.act(|ctx| ctx.states.is(PlayerEntry::Closed)),
    "no one can join"
  );
  assert!(!sling_live(&s), "the playfield is off");

  s.close_switch(DOOR);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert!(reactivated.take().contains(&game), "and picked up again");
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Active)));
  assert!(sling_live(&s), "with the playfield live");
}

#[test]
fn going_back_to_the_door_warning_gives_the_game_back() {
  let mut s = start();
  s.hit_switch(START);
  s.open_switch(DOOR);
  s.hit_switch(SELECT);
  s.hit_switch(BACK);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
}

#[test]
fn with_no_game_the_menu_holds_the_slot_and_attract_stays_off() {
  let mut s = start();
  s.open_switch(DOOR);
  s.hit_switch(SELECT);
  assert_eq!(holder(&mut s), Some("OperatorMenuSystem"));
  assert!(
    s.act(|ctx| ctx.states.is(PlayerEntry::Closed)),
    "no game can start"
  );

  s.close_switch(DOOR);
  assert_eq!(holder(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}

#[test]
fn a_ball_that_drains_while_the_game_is_paused_is_served_again_when_it_picks_up() {
  let mut s = start();
  let turns = s.record(|e: &RoutineStarted<TurnStarting>| e.routine.turn);
  let drains = s.record(|e: &RoutineStarted<BallDraining>| e.routine.count);
  let ejects = |s: &Scenario| s.hardware().driver(EJECT).unwrap().taps;
  let settle = Duration::from_secs(2);

  // the first ball is ejected straight into play
  s.hit_switch(START);
  s.open_switch(TROUGH[1]);
  s.advance(settle);
  assert!(s.act(|ctx| ctx.states.is(TurnPhase::Active)));
  assert_eq!(ejects(&s), 1);

  // with the menu open the flippers are dead, and the ball rolls down the drain
  s.open_switch(DOOR);
  s.hit_switch(SELECT);
  s.close_switch(TROUGH[1]);
  s.advance(Duration::from_secs(10));
  assert_eq!(ejects(&s), 1, "nothing is launched while paused");

  s.close_switch(DOOR);
  assert_eq!(ejects(&s), 2, "the ball is put back into play");
  s.open_switch(TROUGH[1]);
  s.advance(Duration::from_secs(5));
  assert!(s.act(|ctx| ctx.states.is(TurnPhase::Active)));
  assert!(drains.take().is_empty(), "the player didn't lose it");
  assert_eq!(turns.take(), [0], "the turn goes on");
}

#[test]
fn there_is_no_ball_search_while_the_game_is_paused() {
  let mut s = start_with_plunge_lane();
  s.hit_switch(START);
  eject_into_lane(&mut s);
  plunge(&mut s);

  pause(&mut s);
  s.advance(Duration::from_secs(60));
  assert_eq!(pops(&s), 0);

  // the game picking up again starts the delay over
  s.close_switch(DOOR);
  s.advance(Duration::from_secs(14));
  assert_eq!(pops(&s), 0);
  s.advance(Duration::from_secs(2));
  assert_eq!(pops(&s), 1);

  // pausing partway through a search ends the search
  pause(&mut s);
  s.advance(Duration::from_secs(30));
  assert_eq!(pops(&s), 1);
}

#[test]
fn a_served_ball_that_drains_while_the_game_is_paused_is_served_again() {
  let mut s = start_with_plunge_lane();
  let turns = s.record(|e: &RoutineStarted<TurnStarting>| e.routine.turn);
  s.hit_switch(START);
  eject_into_lane(&mut s);
  assert!(s.act(|ctx| ctx.states.is(TurnPhase::Starting)));

  // plunged with the menu open, the ball rolls down a dead playfield
  pause(&mut s);
  plunge(&mut s);
  drain(&mut s);
  s.advance(Duration::from_secs(5));
  assert_eq!(ejects(&s), 1, "nothing is launched while paused");

  s.close_switch(DOOR);
  assert_eq!(ejects(&s), 2);
  assert_eq!(turns.take(), [0], "the turn goes on");
}

#[test]
fn a_turn_waiting_for_its_ball_completes_if_it_came_home_while_the_game_was_paused() {
  let mut s = start_with_plunge_lane();
  let turns = s.record(|e: &RoutineStarted<TurnStarting>| e.routine.turn);
  s.hit_switch(START);
  eject_into_lane(&mut s);
  plunge(&mut s);

  // a tilt ends the turn at once, while the ball is still rolling down
  s.act(|ctx| ctx.tilt());
  s.advance(Duration::from_millis(100));
  assert!(s.act(|ctx| ctx.states.is(TurnPhase::Ending)));

  pause(&mut s);
  drain(&mut s);
  s.advance(Duration::from_secs(5));
  assert_eq!(turns.take(), [0]);

  s.close_switch(DOOR);
  assert_eq!(turns.take(), [1], "the next turn has begun");
}

#[test]
fn a_ball_save_picks_up_where_it_was_after_a_pause() {
  let mut s = start_with_plunge_lane();
  let saves = s.record(|e: &BallSaved| e.count);
  s.hit_switch(START);
  eject_into_lane(&mut s);
  plunge(&mut s);
  assert!(s.act(|ctx| ctx.states.is(TurnPhase::Active)));

  // far longer than the ball save lasts
  pause(&mut s);
  s.advance(Duration::from_secs(60));
  s.close_switch(DOOR);

  drain(&mut s);
  assert_eq!(saves.take(), [1]);
}

/// The operator opens the menu and starts the switch test from it
fn start_switch_test(s: &mut Scenario) {
  pause(s);
  s.hit_switch(INC);
  s.hit_switch(SELECT);
}

fn switch_test(s: &mut Scenario) -> Option<SwitchTestView> {
  s.act(|ctx| {
    ctx
      .systems
      .with::<SwitchTestSystem, _>(|test| test.view())
      .flatten()
  })
}

fn menu_page(s: &mut Scenario) -> Option<OperatorMenuPage> {
  s.act(|ctx| {
    ctx
      .systems
      .with::<OperatorMenuSystem, _>(|menu| menu.view().map(|view| view.page))
      .flatten()
  })
}

#[test]
fn a_tool_started_from_the_menu_takes_over_from_it_and_hands_back() {
  let mut s = start();
  s.hit_switch(START);
  start_switch_test(&mut s);
  assert_eq!(holder(&mut s), Some("SwitchTestSystem"));
  assert_eq!(menu_page(&mut s), None, "the menu draws nothing meanwhile");
  assert_eq!(
    switch_test(&mut s).unwrap().last,
    None,
    "the press that started it isn't reported"
  );
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Paused)));

  s.close_switch(SLING);
  assert_eq!(
    switch_test(&mut s).unwrap().last,
    Some(SwitchChange {
      name: SLING,
      closed: true
    })
  );
  s.open_switch(SLING);
  s.hit_switch(INC);
  assert_eq!(switch_test(&mut s).unwrap().last.unwrap().name, INC);

  s.hit_switch(BACK);
  assert_eq!(holder(&mut s), Some("OperatorMenuSystem"));
  assert_eq!(switch_test(&mut s), None);
  assert_eq!(
    menu_page(&mut s),
    Some(OperatorMenuPage::Lines),
    "back where it was, not a step further back"
  );
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Paused)));

  s.hit_switch(BACK);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
}

#[test]
fn closing_the_door_ends_a_running_tool_and_gives_the_game_back() {
  let mut s = start();
  s.hit_switch(START);
  start_switch_test(&mut s);

  s.close_switch(DOOR);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert_eq!(switch_test(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Active)));

  // opened again, it's the door warning, and no tool
  s.open_switch(DOOR);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert_eq!(menu_page(&mut s), Some(OperatorMenuPage::DoorOpen));
  assert_eq!(switch_test(&mut s), None);
}

#[test]
fn closing_the_door_with_no_game_ends_a_running_tool_and_frees_the_slot() {
  let mut s = start();
  start_switch_test(&mut s);
  assert_eq!(holder(&mut s), Some("SwitchTestSystem"));
  s.close_switch(DOOR);
  assert_eq!(holder(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}
