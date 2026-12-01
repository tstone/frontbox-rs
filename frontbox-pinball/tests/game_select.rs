//! `GameSelectSystem` on virtual hardware: game types selected and games started, other programs holding the
//! `MachineProgram` slot, and what the rest of the machine reads of it

use std::sync::LazyLock;

use frontbox_core::prelude::*;
use frontbox_core::testing::Scenario;
use frontbox_pinball::*;

// The machine: a two-ball trough, a start button, and two flipper buttons. Its game manager runs two game types, and
// it has a jukebox. Holding both flipper buttons opens the menu, or the start of the left one for longer. In the menu
// the flipper buttons move the highlight and start chooses.

const TROUGH: [&str; 2] = ["trough_1", "trough_2"];
const EJECT: &str = "trough_eject";
const START: &str = "start";
const LEFT: &str = "left_flipper_button";
const RIGHT: &str = "right_flipper_button";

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
static LEFT_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(LEFT).build());
static RIGHT_SWITCH: LazyLock<SwitchDefinition> =
  LazyLock::new(|| SwitchDefinition::new(RIGHT).build());
static EJECT_COIL: LazyLock<DriverDefinition> =
  LazyLock::new(|| TroughSystem::eject_coil_definition(EJECT).build());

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
    content_path: None,
    ..BootConfig::default()
  });
  app
    .system(StandardBallManager::builder(TROUGH, EJECT).build())
    .system(
      GameSelectSystem::new(STANDARD)
        .menu_activity(
          MenuActivity::new(JUKEBOX, |ctx| {
            ctx
              .systems
              .with::<Jukebox, _>(|jukebox| jukebox.start(ctx.into()))
              .unwrap_or(false)
          })
          .description("Play any track"),
        )
        .menu_opens_when_held(SwitchQ::names([LEFT, RIGHT]), Duration::from_millis(1250))
        .menu_opens_when_held(SwitchQ::name(LEFT), Duration::from_millis(2500))
        .menu_switches(
          SwitchQ::name(LEFT),
          SwitchQ::name(RIGHT),
          SwitchQ::name(START),
        ),
    )
    .system(
      CompetitiveGame::new(2, vec![], SwitchQ::name(START)).game_types([
        STANDARD.into(),
        GameType::new(DOUBLES)
          .teams(2)
          .description("Two against two"),
      ]),
    )
    .system(Jukebox::default())
    .system(LedTest::default())
    .system(CreditsSystem::new(SwitchQ::name(START)));
  Scenario::new(app).closed(TROUGH).start()
}

/// Plays while it holds the slot, until it's told to stop
#[derive(Default)]
struct Jukebox {
  handle: SystemHandle,
}

impl Jukebox {
  /// Starts playing, if the machine isn't doing anything else
  fn start(&mut self, ctx: &ServiceContext) -> bool {
    ctx
      .for_system(self.handle)
      .slots
      .claim::<MachineProgram>()
      .is_ok()
  }
}

#[derive(serde::Serialize, Event)]
struct JukeboxStopped;

#[derive(serde::Serialize, Event)]
struct SongPlayed;

#[derive(serde::Serialize, Event)]
struct SongRequested;

impl System for Jukebox {
  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.slots.holds::<MachineProgram>()
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<SongRequested>() {
      ctx.emit(SongPlayed);
    } else if event.is::<JukeboxStopped>() {
      ctx.slots.release::<MachineProgram>();
    }
  }
}

/// For the operator, so not in the player's menu
#[derive(Default)]
struct LedTest {
  handle: SystemHandle,
}

impl LedTest {
  fn start(&mut self, ctx: &ServiceContext) -> bool {
    ctx
      .for_system(self.handle)
      .slots
      .claim::<MachineProgram>()
      .is_ok()
  }
}

impl System for LedTest {
  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.slots.holds::<MachineProgram>()
  }
}

fn select(s: &mut Scenario, name: &str) -> bool {
  s.act(|ctx| ctx.select_game_type(name))
}

fn start_jukebox(s: &mut Scenario) -> bool {
  s.act(|ctx| {
    ctx
      .systems
      .with::<Jukebox, _>(|jukebox| jukebox.start(ctx.into()))
      .unwrap()
  })
}

fn selected(s: &mut Scenario) -> &'static str {
  s.act(|ctx| ctx.states.get::<SelectedGameType>().0)
}

/// The type name of the system holding the slot, without its path
fn holder(s: &mut Scenario) -> Option<&'static str> {
  s.act(|ctx| ctx.slots.holder::<MachineProgram>())
    .map(|holder| holder.name.rsplit("::").next().unwrap())
}

fn menu(s: &mut Scenario) -> ActivityMenu {
  s.act(|ctx| ctx.states.get::<ActivityMenu>())
}

/// Holds both flipper buttons until the menu opens, and lets them go
fn open_menu(s: &mut Scenario) {
  s.close_switch(LEFT);
  s.close_switch(RIGHT);
  s.advance(Duration::from_millis(1300));
  s.open_switch(LEFT);
  s.open_switch(RIGHT);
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
  assert_eq!(selected(&mut s), STANDARD);
  assert_eq!(holder(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}

#[test]
fn a_start_press_starts_a_game_of_the_selected_type() {
  let mut s = start();
  s.hit_switch(START);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert_eq!(player_count(&mut s), 1);
  assert!(s.act(|ctx| ctx.states.is(GamePhase::Active)));
}

#[test]
fn selecting_a_game_type_doesnt_start_it() {
  let mut s = start();
  assert!(select(&mut s, DOUBLES));
  assert_eq!(selected(&mut s), DOUBLES);
  assert_eq!(holder(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(GamePhase::None)));

  s.hit_switch(START);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert_eq!(selected(&mut s), DOUBLES);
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
  assert_eq!(holder(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(GamePhase::None)));
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}

#[test]
fn the_default_is_selected_again_after_a_game() {
  let mut s = start();
  select(&mut s, DOUBLES);
  s.hit_switch(START);
  s.act(|ctx| ctx.quit_game(GameEndReason::Quit));

  assert_eq!(selected(&mut s), STANDARD);
}

#[test]
fn a_program_runs_while_it_holds_the_slot() {
  let mut s = start();
  let songs = s.record(|_: &SongPlayed| ());
  s.emit(SongRequested);
  assert!(songs.take().is_empty(), "it isn't active until it starts");

  assert!(start_jukebox(&mut s));
  assert_eq!(holder(&mut s), Some("Jukebox"));
  assert_eq!(selected(&mut s), STANDARD);
  s.emit(SongRequested);
  assert_eq!(songs.take().len(), 1);
}

#[test]
fn no_player_is_added_while_another_program_runs() {
  let mut s = start();
  let added = s.record(|_: &PlayerAdded| ());
  start_jukebox(&mut s);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Closed)));

  s.hit_switch(START);
  assert!(added.take().is_empty());
  assert!(s.act(|ctx| ctx.states.is(GamePhase::None)));

  // once it's over, the next press starts a game
  s.emit(JukeboxStopped);
  assert_eq!(holder(&mut s), None);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
  s.hit_switch(START);
  assert_eq!(added.take().len(), 1);
}

#[test]
fn only_the_system_holding_the_slot_can_let_it_go() {
  let mut s = start();
  start_jukebox(&mut s);

  // from the test's own system, which doesn't hold it
  s.act(|ctx| ctx.slots.release::<MachineProgram>());
  assert_eq!(holder(&mut s), Some("Jukebox"));
}

#[test]
fn nothing_is_selected_or_started_during_a_game() {
  let mut s = start();
  s.hit_switch(START);

  assert!(!select(&mut s, DOUBLES));
  assert!(!start_jukebox(&mut s));
  assert_eq!(selected(&mut s), STANDARD);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
}

#[test]
fn a_game_type_the_game_manager_doesnt_have_isnt_selected() {
  let mut s = start();
  assert!(!select(&mut s, "Tournament"));
  assert!(!select(&mut s, JUKEBOX), "it isn't a game type");
  assert_eq!(selected(&mut s), STANDARD);
}

#[test]
fn holding_the_buttons_opens_the_menu_at_the_selected_game_type() {
  let mut s = start();
  assert!(!menu(&mut s).is_open());
  assert_eq!(menu(&mut s).activities, [STANDARD, DOUBLES, JUKEBOX]);

  s.close_switch(LEFT);
  s.close_switch(RIGHT);
  s.advance(Duration::from_millis(1000));
  assert!(!menu(&mut s).is_open(), "not held for long enough yet");
  s.advance(Duration::from_millis(300));
  assert_eq!(menu(&mut s).highlighted, Some(STANDARD));
  assert_eq!(menu(&mut s).highlighted_index(), Some(0));
}

#[test]
fn another_held_button_opens_the_menu_too() {
  let mut s = start();
  s.close_switch(LEFT);
  s.advance(Duration::from_millis(2000));
  assert!(!menu(&mut s).is_open(), "not held for long enough yet");
  s.advance(Duration::from_millis(600));
  assert!(menu(&mut s).is_open());

  // letting go of it doesn't move the highlight
  s.open_switch(LEFT);
  assert_eq!(menu(&mut s).highlighted, Some(STANDARD));
}

#[test]
fn the_highlight_goes_around_the_activities() {
  let mut s = start();
  open_menu(&mut s);

  s.hit_switch(RIGHT);
  assert_eq!(menu(&mut s).highlighted, Some(DOUBLES));
  s.hit_switch(RIGHT);
  assert_eq!(menu(&mut s).highlighted, Some(JUKEBOX));
  s.hit_switch(RIGHT);
  assert_eq!(menu(&mut s).highlighted, Some(STANDARD));
  s.hit_switch(LEFT);
  assert_eq!(menu(&mut s).highlighted, Some(JUKEBOX));

  // nothing is picked until it's chosen
  assert_eq!(selected(&mut s), STANDARD);
  assert_eq!(holder(&mut s), None);
}

#[test]
fn choosing_a_game_type_selects_it_without_starting_a_game() {
  let mut s = start();
  let added = s.record(|_: &PlayerAdded| ());
  let refused = s.record(|refused: &StartRefused| refused.reason);
  open_menu(&mut s);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Closed)));
  s.hit_switch(RIGHT);

  // the press that chooses doesn't also start a game
  s.hit_switch(START);
  assert!(!menu(&mut s).is_open());
  assert_eq!(selected(&mut s), DOUBLES);
  assert_eq!(holder(&mut s), None);
  assert!(added.take().is_empty());
  assert_eq!(refused.take(), [StartRefusedReason::MenuOpen]);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));

  // the next one does
  s.hit_switch(START);
  assert_eq!(holder(&mut s), Some("CompetitiveGame"));
  assert_eq!(added.take().len(), 1);
}

#[test]
fn choosing_an_activity_starts_it() {
  let mut s = start();
  open_menu(&mut s);
  s.hit_switch(LEFT);
  s.hit_switch(START);

  assert!(!menu(&mut s).is_open());
  assert_eq!(holder(&mut s), Some("Jukebox"));
}

#[test]
fn the_menu_doesnt_open_while_anything_runs() {
  let mut s = start();
  s.hit_switch(START);
  open_menu(&mut s);
  assert!(!menu(&mut s).is_open());

  s.act(|ctx| ctx.quit_game(GameEndReason::Quit));
  start_jukebox(&mut s);
  open_menu(&mut s);
  assert!(!menu(&mut s).is_open());
}

#[test]
fn the_menu_buttons_do_nothing_while_its_closed() {
  let mut s = start();
  s.hit_switch(RIGHT);
  s.hit_switch(LEFT);
  assert!(!menu(&mut s).is_open());
  assert_eq!(selected(&mut s), STANDARD);
}

#[test]
fn a_closed_menu_leaves_the_selection_as_it_was() {
  let mut s = start();
  open_menu(&mut s);
  s.hit_switch(RIGHT);

  s.act(|ctx| {
    ctx
      .systems
      .expect::<GameSelectSystem>()
      .close_menu(ctx.into())
  });
  assert!(!menu(&mut s).is_open());
  assert_eq!(selected(&mut s), STANDARD);
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Open)));
}

#[test]
fn the_menu_closes_when_no_button_is_pressed_for_a_while() {
  let mut s = start();
  open_menu(&mut s);
  s.advance(Duration::from_secs(20));
  s.hit_switch(RIGHT);

  // counted from the last press
  s.advance(Duration::from_secs(20));
  assert!(menu(&mut s).is_open());
  s.advance(Duration::from_secs(11));
  assert!(!menu(&mut s).is_open());
  assert_eq!(selected(&mut s), STANDARD);
}

#[test]
fn a_program_the_menu_doesnt_list_is_started_through_its_system() {
  let mut s = start();
  open_menu(&mut s);
  assert!(!menu(&mut s).activities.contains(&"LED Test"));

  let started = s.act(|ctx| {
    ctx
      .systems
      .with::<LedTest, _>(|test| test.start(ctx.into()))
      .unwrap()
  });
  assert!(started);
  assert_eq!(holder(&mut s), Some("LedTest"));
  assert!(
    !menu(&mut s).is_open(),
    "the machine is doing something else"
  );
  assert!(s.act(|ctx| ctx.states.is(PlayerEntry::Closed)));
}

#[test]
fn the_menu_has_each_description() {
  let mut s = start();
  let menu = menu(&mut s);
  assert_eq!(menu.description(DOUBLES), Some("Two against two"));
  assert_eq!(menu.description(JUKEBOX), Some("Play any track"));
  assert_eq!(menu.description(STANDARD), None);
}
