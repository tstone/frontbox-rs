//! The operator menu on virtual hardware, with a game: opening it takes the `MachineProgram` slot from the game, which
//! stops until the menu gives it back

use std::sync::LazyLock;

use frontbox_core::machine::DriverTrigger;
use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_display::menu::{MenuSwitches, OperatorMenuSystem};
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
static MENU: LazyLock<MenuSection> =
  LazyLock::new(|| MenuSection::root().section(MenuSection::new("Audio")));

fn start() -> Scenario {
  let mut board = IoBoard::custom(16, 8, DriverVoltage::High)
    .wire_driver(0, &EJECT_COIL)
    .wire_driver(1, &SLING_COIL);
  for (pin, switch) in TROUGH_SWITCHES
    .iter()
    .chain(OTHER_SWITCHES.iter())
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
    .system(StandardBallManager::builder(TROUGH, EJECT).build())
    .system(GameSelectSystem::new("Standard"))
    .system(CompetitiveGame::new(2, vec![], SwitchQ::name(START)))
    .system(CreditsSystem::new(SwitchQ::name(START)))
    .system(PlayfieldDrivers::new(DriverQ::name(SLING)))
    .system(OperatorMenuSystem::new(
      MenuSwitches {
        coin_door: DOOR,
        back_btn: BACK,
        select_btn: SELECT,
        inc_btn: INC,
        dec_btn: DEC,
      },
      &MENU,
    ));
  Scenario::new(app)
    .closed(TROUGH.iter().copied().chain([DOOR]))
    .start()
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
