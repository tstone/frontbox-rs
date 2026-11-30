//! Three shots on virtual hardware: two orbits, where the center orbit feeds the left one from behind, and a ramp with
//! a dedupe time and a hit scene.

use std::sync::LazyLock;
use std::time::Duration;

use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_lighting::prelude::*;
use frontbox_pinball::*;

struct LeftOrbit;
struct CenterOrbit;
struct Ramp;

const LEFT_ORBIT: &str = "left_orbit";
const CENTER_ORBIT: &str = "center_orbit";
const RAMP: &str = "ramp";

const DEDUPE_TIME: Duration = Duration::from_millis(1500);
const BACK_ENTRANCE_WINDOW: Duration = Duration::from_millis(800);
/// How long the ramp's hit scene is
const HIT_SCENE_LENGTH: Duration = Duration::from_millis(500);

static LEFT_ORBIT_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(LEFT_ORBIT).build());
static CENTER_ORBIT_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(CENTER_ORBIT).build());
static RAMP_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(RAMP).build());

/// A scene that plays once, on a light the machine doesn't have
fn hit_scene() -> PlayableScene<Completes> {
  let scene = r#"Scene(
      version: 2,
      timing: (duration: 0.5, cycle: Times(1)),
      layers: [Lights(lights: Name("ramp_light"), surface: Sequence, layer: (fill: (base: Solid(Fixed(255, 0, 0, 255)))))],
    )"#;
  PlayableScene::completing(Scene::load(scene).unwrap()).unwrap()
}

fn app() -> App {
  let mut app = App::new(BootConfig {
    io_network: IoNetwork::new(vec![
      IoBoard::custom(8, 8, DriverVoltage::High)
        .wire_switch(0, &LEFT_ORBIT_SWITCH)
        .wire_switch(1, &CENTER_ORBIT_SWITCH)
        .wire_switch(2, &RAMP_SWITCH),
    ]),
    config_path: None,
    metrics_path: None,
    content_path: None,
    ..BootConfig::default()
  });
  app
    .system(SceneSystem::new())
    .system(
      ShotSystem::<LeftOrbit>::new(LEFT_ORBIT)
        .back_entrance_switch(CENTER_ORBIT, BACK_ENTRANCE_WINDOW),
    )
    .system(ShotSystem::<CenterOrbit>::new(CENTER_ORBIT))
    .system(
      ShotSystem::<Ramp>::new(RAMP)
        .dedupe_time(DEDUPE_TIME)
        .hit_scene(hit_scene()),
    );
  app
}

/// A scenario with a turn being played
fn in_turn() -> Scenario {
  let mut s = Scenario::new(app()).start();
  s.act(|ctx| ctx.states.set(TurnPhase::Active));
  s
}

/// A little past `duration`, so a timer due at it has fired
fn past(duration: Duration) -> Duration {
  duration + Duration::from_millis(50)
}

#[test]
fn the_switch_closing_is_a_hit() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<CenterOrbit>| ());

  s.hit_switch(CENTER_ORBIT);
  s.hit_switch(CENTER_ORBIT);
  assert_eq!(hits.take().len(), 2);
}

#[test]
fn the_switch_closing_while_a_turn_starts_is_a_hit() {
  let mut s = Scenario::new(app()).start();
  s.act(|ctx| ctx.states.set(TurnPhase::Starting));
  let hits = s.record(|_: &ShotHit<CenterOrbit>| ());

  s.hit_switch(CENTER_ORBIT);
  assert_eq!(hits.take().len(), 1);
}

#[test]
fn outside_a_turn_the_switch_closing_is_not_a_hit() {
  let mut s = Scenario::new(app()).start();
  let hits = s.record(|_: &ShotHit<CenterOrbit>| ());

  s.hit_switch(CENTER_ORBIT);
  s.act(|ctx| ctx.states.set(TurnPhase::Ending));
  s.hit_switch(CENTER_ORBIT);
  assert!(hits.take().is_empty());
}

#[test]
fn a_repeat_within_the_dedupe_time_is_not_a_hit() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<Ramp>| ());

  s.hit_switch(RAMP);
  s.advance(DEDUPE_TIME / 2);
  s.hit_switch(RAMP);
  assert_eq!(hits.take().len(), 1);
}

#[test]
fn a_repeat_after_the_dedupe_time_is_a_hit() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<Ramp>| ());

  s.hit_switch(RAMP);
  s.advance(past(DEDUPE_TIME));
  s.hit_switch(RAMP);
  assert_eq!(hits.take().len(), 2);
}

#[test]
fn ignored_repeats_do_not_extend_the_dedupe_time() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<Ramp>| ());

  s.hit_switch(RAMP);
  s.advance(DEDUPE_TIME - Duration::from_millis(100));
  s.hit_switch(RAMP);
  s.advance(Duration::from_millis(200));
  s.hit_switch(RAMP);
  assert_eq!(hits.take().len(), 2);
}

#[test]
fn a_ball_from_the_back_entrance_is_not_a_hit() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<LeftOrbit>| ());
  let feeder_hits = s.record(|_: &ShotHit<CenterOrbit>| ());

  s.hit_switch(CENTER_ORBIT);
  s.advance(BACK_ENTRANCE_WINDOW / 2);
  s.hit_switch(LEFT_ORBIT);
  assert!(hits.take().is_empty());
  assert_eq!(feeder_hits.take().len(), 1);
}

#[test]
fn after_the_back_entrance_window_the_switch_closing_is_a_hit() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<LeftOrbit>| ());

  s.hit_switch(CENTER_ORBIT);
  s.advance(past(BACK_ENTRANCE_WINDOW));
  s.hit_switch(LEFT_ORBIT);
  assert_eq!(hits.take().len(), 1);
}

#[test]
fn the_back_entrance_ignores_only_one_ball() {
  let mut s = in_turn();
  let hits = s.record(|_: &ShotHit<LeftOrbit>| ());

  s.hit_switch(CENTER_ORBIT);
  s.hit_switch(LEFT_ORBIT);
  s.hit_switch(LEFT_ORBIT);
  assert_eq!(hits.take().len(), 1);
}

#[test]
fn each_shot_only_hears_its_own_switch() {
  let mut s = in_turn();
  let left = s.record(|_: &ShotHit<LeftOrbit>| ());
  let ramp = s.record(|_: &ShotHit<Ramp>| ());

  s.hit_switch(CENTER_ORBIT);
  assert!(left.take().is_empty());
  assert!(ramp.take().is_empty());
}

#[test]
fn a_hit_plays_the_hit_scene() {
  let mut s = in_turn();
  let completed = s.record(|_: &ScenePlaybackCompleted| ());

  s.hit_switch(RAMP);
  s.advance(past(HIT_SCENE_LENGTH));
  assert_eq!(completed.take().len(), 1);
}

#[test]
fn an_ignored_closure_does_not_play_the_hit_scene() {
  let mut s = in_turn();
  let completed = s.record(|_: &ScenePlaybackCompleted| ());

  s.hit_switch(RAMP);
  s.advance(Duration::from_millis(100));
  s.hit_switch(RAMP);
  s.advance(past(HIT_SCENE_LENGTH));
  assert_eq!(completed.take().len(), 1);
}
