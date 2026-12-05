//! `JukeboxSystem` on virtual hardware: started from the program menu, worked with the buttons, and left by holding
//! both flipper buttons

use std::sync::LazyLock;

use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_pinball::*;
use frontbox_sound::MusicSystem;

const TROUGH: [&str; 2] = ["trough_1", "trough_2"];
const EJECT: &str = "trough_eject";
const START: &str = "start";
const LEFT: &str = "left_flipper_button";
const RIGHT: &str = "right_flipper_button";

static TROUGH_SWITCHES: LazyLock<Vec<SwitchDefinition>> = LazyLock::new(|| {
  TROUGH
    .iter()
    .map(|name| TroughSystem::switch_definition(name).build())
    .collect()
});
static START_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(START).build());
static LEFT_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(LEFT).build());
static RIGHT_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(RIGHT).build());
static EJECT_COIL: LazyLock<DriverDefinition> =
  LazyLock::new(|| TroughSystem::eject_coil_definition(EJECT).build());

/// A content folder of its own with two tracks
fn content() -> std::path::PathBuf {
  static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
  let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
  let folder =
    std::env::temp_dir().join(format!("frontbox-jukebox-test-{}-{id}", std::process::id()));
  std::fs::create_dir_all(folder.join("music")).unwrap();
  for name in ["music/a.mp3", "music/b.mp3"] {
    std::fs::write(folder.join(name), b"").unwrap();
  }
  folder
}

fn start() -> Scenario {
  let mut board = IoBoard::custom(16, 8, DriverVoltage::High)
    .wire_switch(4, &START_SWITCH)
    .wire_switch(5, &LEFT_SWITCH)
    .wire_switch(6, &RIGHT_SWITCH)
    .wire_driver(0, &EJECT_COIL);
  for (pin, switch) in TROUGH_SWITCHES.iter().enumerate() {
    board = board.wire_switch(pin as u16, switch);
  }

  let mut app = App::new(BootConfig {
    io_network: IoNetwork::new(vec![board]),
    config_path: None,
    metrics_path: None,
    content_path: Some(content()),
    ..BootConfig::default()
  });
  app
    .system(MusicSystem::new())
    .system(StandardBallManager::builder(TROUGH, EJECT).build())
    .system(
      GameSelectSystem::new("Standard")
        .menu_program(JukeboxSystem::menu_program())
        .menu_opens_when_held(SwitchQ::name(LEFT), Duration::from_millis(2500))
        .menu_switches(
          SwitchQ::name(LEFT),
          SwitchQ::name(RIGHT),
          SwitchQ::name(START),
        ),
    )
    .system(
      CompetitiveGame::new(2, vec![], SwitchQ::name(START))
        .game_types([GameType::from("Standard")]),
    )
    .system(
      JukeboxSystem::new()
        .browse_switches(SwitchQ::name(LEFT), SwitchQ::name(RIGHT))
        .play_switch(SwitchQ::name(START))
        .ends_when_held(SwitchQ::name(START), Duration::from_millis(1250))
        .ends_when_held(SwitchQ::names([LEFT, RIGHT]), Duration::from_secs(1)),
    )
    .system(CreditsSystem::new(SwitchQ::name(START)));
  Scenario::new(app).closed(TROUGH).start()
}

/// The type name of the system holding the slot, without its path
fn holder(s: &mut Scenario) -> Option<&'static str> {
  s.act(|ctx| ctx.slots.holder::<MachineProgram>())
    .map(|holder| holder.name.rsplit("::").next().unwrap())
}

fn view(s: &mut Scenario) -> Option<JukeboxView> {
  s.act(|ctx| ctx.states.get::<Jukebox>().0)
}

/// Opens the menu, highlights the jukebox after the one game type, and chooses it
fn start_jukebox(s: &mut Scenario) {
  s.close_switch(LEFT);
  s.advance(Duration::from_millis(2600));
  s.open_switch(LEFT);
  s.hit_switch(RIGHT);
  s.hit_switch(START);
  assert_eq!(holder(s), Some("JukeboxSystem"));
}

#[test]
fn the_press_that_starts_it_plays_nothing_and_the_next_one_plays() {
  let mut s = start();
  start_jukebox(&mut s);
  assert_eq!(view(&mut s).unwrap().playing, None);

  s.hit_switch(START);
  assert_eq!(view(&mut s).unwrap().playing, Some(0));
}

#[test]
fn holding_both_flipper_buttons_ends_it() {
  let mut s = start();
  start_jukebox(&mut s);

  s.close_switch(LEFT);
  s.close_switch(RIGHT);
  s.advance(Duration::from_millis(1100));
  assert_eq!(holder(&mut s), None);
  assert_eq!(view(&mut s), None);
}

#[test]
fn play_on_the_track_thats_playing_stops_it() {
  let mut s = start();
  start_jukebox(&mut s);
  s.hit_switch(START);
  s.hit_switch(START);
  assert_eq!(view(&mut s).unwrap().playing, None);
  assert_eq!(holder(&mut s), Some("JukeboxSystem"));
}

#[test]
fn holding_start_ends_it_but_not_the_press_that_started_it() {
  let mut s = start();
  s.close_switch(LEFT);
  s.advance(Duration::from_millis(2600));
  s.open_switch(LEFT);
  s.hit_switch(RIGHT);
  // chosen from the menu, and held on to
  s.close_switch(START);
  s.advance(Duration::from_millis(1500));
  assert_eq!(holder(&mut s), Some("JukeboxSystem"));
  s.open_switch(START);

  s.close_switch(START);
  s.advance(Duration::from_millis(1300));
  assert_eq!(holder(&mut s), None);
}
