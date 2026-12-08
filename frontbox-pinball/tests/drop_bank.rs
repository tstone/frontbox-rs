//! Two drop banks on virtual hardware: one of three targets with a short sweep window, and one of two with the defaults.

use std::sync::LazyLock;
use std::time::Duration;

use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_pinball::*;

struct Left;
struct Right;

const LEFT_TARGETS: [&str; 3] = ["left_drop1", "left_drop2", "left_drop3"];
const LEFT_COIL: &str = "left_drop_coil";
const RIGHT_TARGETS: [&str; 2] = ["right_drop1", "right_drop2"];
const RIGHT_COIL: &str = "right_drop_coil";

const SWEEP_WINDOW: Duration = Duration::from_millis(600);
const RESET_DELAY: Duration = Duration::from_millis(300);

static SWITCHES: LazyLock<Vec<SwitchDefinition>> = LazyLock::new(|| {
  LEFT_TARGETS
    .iter()
    .chain(RIGHT_TARGETS.iter())
    .map(|name| SwitchDefinition::new(name).build())
    .collect()
});
static LEFT_DRIVER: LazyLock<DriverDefinition> = LazyLock::new(|| {
  DriverDefinitionBuilder::new(LEFT_COIL)
    .mode(DriverMode::pulse().build())
    .build()
});
static RIGHT_DRIVER: LazyLock<DriverDefinition> = LazyLock::new(|| {
  DriverDefinitionBuilder::new(RIGHT_COIL)
    .mode(DriverMode::pulse().build())
    .build()
});

fn app() -> App {
  let board = SWITCHES
    .iter()
    .enumerate()
    .fold(IoBoard::custom(8, 8, DriverVoltage::High), |board, (pin, switch)| {
      board.wire_switch(pin as u16, switch)
    })
    .wire_driver(0, &LEFT_DRIVER)
    .wire_driver(1, &RIGHT_DRIVER);
  let mut app = App::new(BootConfig {
    io_network: IoNetwork::new(vec![board]),
    config_path: None,
    metrics_path: None,
    content_path: None,
    ..BootConfig::default()
  });
  app
    .system(
      DropBankSystem::<Left>::new(LEFT_TARGETS, LEFT_COIL)
        .sweep_window(SWEEP_WINDOW)
        .reset_delay(RESET_DELAY),
    )
    .system(DropBankSystem::<Right>::new(RIGHT_TARGETS, RIGHT_COIL));
  app.routine::<BallSearching>(routine![DropBankSystem<Left>, DropBankSystem<Right>]);
  app
}

fn taps(s: &Scenario, coil: &str) -> u32 {
  s.hardware().driver(coil).unwrap().taps
}

/// A little past `duration`, so a timer due at it has fired
fn past(duration: Duration) -> Duration {
  duration + Duration::from_millis(50)
}

/// The coil raised the targets: their switches open
fn raised(s: &mut Scenario, targets: &[&'static str]) {
  for target in targets {
    s.open_switch(target);
  }
}

#[test]
fn each_target_going_down_is_a_hit_and_all_of_them_clear_the_bank() {
  let mut s = Scenario::new(app()).start();
  let hits = s.record(|e: &DropTargetHit<Left>| e.target);
  let cleared = s.record(|_: &DropBankCleared<Left>| ());

  s.close_switch(LEFT_TARGETS[1]);
  s.advance(Duration::from_secs(2));
  s.close_switch(LEFT_TARGETS[0]);
  assert_eq!(hits.take(), [1, 0]);
  assert!(cleared.take().is_empty());

  s.close_switch(LEFT_TARGETS[2]);
  assert_eq!(hits.take(), [2]);
  assert_eq!(cleared.take().len(), 1);
}

#[test]
fn a_cleared_bank_is_raised_after_the_reset_delay() {
  let mut s = Scenario::new(app()).start();
  for target in LEFT_TARGETS {
    s.close_switch(target);
  }
  assert_eq!(taps(&s, LEFT_COIL), 0, "not under the ball");
  s.advance(past(RESET_DELAY));
  assert_eq!(taps(&s, LEFT_COIL), 1);
}

#[test]
fn every_target_down_within_the_window_is_a_sweep() {
  let mut s = Scenario::new(app()).start();
  let cleared = s.record(|_: &DropBankCleared<Left>| ());
  let swept = s.record(|_: &DropBankSwept<Left>| ());

  s.close_switch(LEFT_TARGETS[0]);
  s.advance(Duration::from_millis(250));
  s.close_switch(LEFT_TARGETS[1]);
  s.advance(Duration::from_millis(250));
  s.close_switch(LEFT_TARGETS[2]);
  assert_eq!(cleared.take().len(), 1);
  assert_eq!(swept.take().len(), 1);
}

#[test]
fn a_bank_cleared_slower_than_the_window_is_not_a_sweep() {
  let mut s = Scenario::new(app()).start();
  let cleared = s.record(|_: &DropBankCleared<Left>| ());
  let swept = s.record(|_: &DropBankSwept<Left>| ());

  s.close_switch(LEFT_TARGETS[0]);
  s.close_switch(LEFT_TARGETS[1]);
  s.advance(past(SWEEP_WINDOW));
  s.close_switch(LEFT_TARGETS[2]);
  assert_eq!(cleared.take().len(), 1);
  assert!(swept.take().is_empty());
}

#[test]
fn the_window_starts_from_a_full_bank() {
  let mut s = Scenario::new(app()).start();
  let swept = s.record(|_: &DropBankSwept<Left>| ());

  // one target was already down, so the last two quickly isn't all of them
  s.close_switch(LEFT_TARGETS[0]);
  s.advance(past(SWEEP_WINDOW));
  s.close_switch(LEFT_TARGETS[1]);
  s.close_switch(LEFT_TARGETS[2]);
  assert!(swept.take().is_empty());

  // once it's raised, a fast clear sweeps it
  s.advance(past(RESET_DELAY));
  raised(&mut s, &LEFT_TARGETS);
  for target in LEFT_TARGETS {
    s.close_switch(target);
  }
  assert_eq!(swept.take().len(), 1);
}

#[test]
fn a_reset_raises_the_targets_at_once() {
  let mut s = Scenario::new(app()).start();
  let cleared = s.record(|_: &DropBankCleared<Left>| ());
  for target in LEFT_TARGETS {
    s.close_switch(target);
  }
  s.act(|ctx| ctx.systems.expect::<DropBankSystem<Left>>().reset(ctx.into()));
  assert_eq!(taps(&s, LEFT_COIL), 1);
  s.advance(past(RESET_DELAY));
  assert_eq!(taps(&s, LEFT_COIL), 1, "the delayed raise was called off");

  // and the bank can be cleared again
  raised(&mut s, &LEFT_TARGETS);
  cleared.take();
  for target in LEFT_TARGETS {
    s.close_switch(target);
  }
  assert_eq!(cleared.take().len(), 1);
}

#[test]
fn each_bank_only_hears_its_own_targets() {
  let mut s = Scenario::new(app()).start();
  let left_hits = s.record(|e: &DropTargetHit<Left>| e.target);
  let right_hits = s.record(|e: &DropTargetHit<Right>| e.target);
  let right_swept = s.record(|_: &DropBankSwept<Right>| ());

  for target in RIGHT_TARGETS {
    s.close_switch(target);
  }
  assert!(left_hits.take().is_empty());
  assert_eq!(right_hits.take(), [0, 1]);
  assert_eq!(right_swept.take().len(), 1);
  s.advance(Duration::from_secs(1));
  assert_eq!(taps(&s, RIGHT_COIL), 1);
  assert_eq!(taps(&s, LEFT_COIL), 0);
}

#[test]
fn a_ball_search_raises_every_bank() {
  let mut s = Scenario::new(app()).start();
  s.act(|ctx| ctx.routines.start(BallSearching { round: 1 }));
  assert_eq!(taps(&s, LEFT_COIL), 1);
  assert_eq!(taps(&s, RIGHT_COIL), 1);
}
