use std::sync::{Arc, LazyLock};

use frontbox_core::prelude::*;
use frontbox_pinball::{Activity, ActivityExt, MachineActivity};
use frontbox_scene::{Scene, ScenePlayer};

use crate::console_hub::ConsoleHub;

/// The name `EditorPreviewSystem` registers its activity under
pub const EDITOR_PREVIEW_ACTIVITY: &str = "Editor Preview";

/// Whether the machine is showing what the console's scene editor is. Add it to the operator menu, to turn the preview
/// on and off from the coin door:
///
/// ```rust,ignore
/// MenuSection::new("Development").configs(vec![frontbox_console::EDITOR_PREVIEW.display()])
/// ```
///
/// It only does anything in an app with an [`EditorPreviewSystem`]. It's off each time the app starts.
pub static EDITOR_PREVIEW: LazyLock<Config<bool>> = LazyLock::new(|| {
  Config::new(
    "Editor Preview",
    "Whether the machine shows the scene open in the console's editor, on its own lights, displays, and speakers. It can only be turned on while no game is running",
    false,
    Toggle,
  )
  .key("editor_preview")
});

/// Shows the scene open in the console's scene editor on the machine itself: its lights, displays, and sounds, at the
/// moment the editor's preview is at, changing as the scene is edited and as the editor plays, pauses, and scrubs.
/// Get one from [`WebTracer::editor_preview`](crate::WebTracer::editor_preview).
///
/// It runs as a utility of the `MachineCoordinator` (`EDITOR_PREVIEW_ACTIVITY`), so it takes the machine over: attract
/// mode stays off and no game can start until it ends. The [`EDITOR_PREVIEW`] config turns it on and off, from the
/// operator menu or the console. Turning it on does nothing while a game or another activity is running, and the
/// config goes back to off.
///
/// It's for writing scenes, so leave it out of a build that goes on a machine people play:
///
/// ```rust,ignore
/// let console = WebTracer::new();
/// app.system(MachineCoordinator::new("Standard"));
/// if cfg!(debug_assertions) {
///   app.system(console.editor_preview());
/// }
/// app.tracer(console);
/// ```
///
/// ## Requires
/// - A `MachineCoordinator` at the root, added to the app first
/// - A `SceneSystem`
pub struct EditorPreviewSystem {
  hub: ConsoleHub,
  /// What's showing, while the preview is running and the editor has sent a scene
  player: Option<ScenePlayer>,
}

impl EditorPreviewSystem {
  pub(crate) fn new(hub: ConsoleHub) -> Self {
    Self { hub, player: None }
  }

  fn is_running(ctx: &SystemContext) -> bool {
    ctx
      .states
      .get::<MachineActivity>()
      .is_running(EDITOR_PREVIEW_ACTIVITY)
  }

  /// Starts or ends the activity to match the config. One that can't start turns the config back off.
  fn follow_config(&mut self, ctx: &SystemContext) {
    let wanted = EDITOR_PREVIEW.get(ctx);
    let running = Self::is_running(ctx);
    if wanted && !running {
      if ctx.select_activity(EDITOR_PREVIEW_ACTIVITY) {
        log::info!(target: "frontbox::console", "Showing the scene editor's preview on the machine");
      } else {
        log::info!(target: "frontbox::console", "The editor preview can't start while something else is running");
        ctx.config.set(&EDITOR_PREVIEW, false);
      }
    } else if !wanted && running {
      log::info!(target: "frontbox::console", "The editor preview ended");
      self.clear(ctx);
      ctx.end_activity();
    }
  }

  fn show(&mut self, preview: MachineScene, ctx: &SystemContext) {
    let same_scene = self.player.as_ref().is_some_and(|player| {
      Arc::ptr_eq(player.scene().scene(), &preview.scene) && player.is_held(ctx)
    });
    // an edit plays from the top, as does one that completed and went
    if !same_scene {
      self.clear(ctx);
      self.player = Some(ScenePlayer::started(preview.scene, ctx));
    }
    let Some(player) = &self.player else {
      return;
    };
    player.set_seed(preview.seed, ctx);
    if preview.playing {
      player.resume(ctx);
    } else {
      player.pause(ctx);
    }
    player.seek(Duration::from_secs_f32(preview.time.max(0.0)), ctx);
  }

  fn clear(&mut self, ctx: &SystemContext) {
    if let Some(mut player) = self.player.take() {
      player.stop(ctx);
    }
  }
}

impl System for EditorPreviewSystem {
  fn description() -> Option<&'static str> {
    Some(
      "Shows the scene open in the console's editor on the machine itself, while the operator has it turned on",
    )
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    ctx.register_activity(Activity::Utility(EDITOR_PREVIEW_ACTIVITY));
    // it's saved with the other settings, and a machine shouldn't come up dark because it was left on
    if EDITOR_PREVIEW.get(ctx) {
      ctx.config.set(&EDITOR_PREVIEW, false);
    }
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    self.clear(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(ConfigChanged(key)) = event.downcast_ref()
      && *key == EDITOR_PREVIEW.display().key
    {
      self.follow_config(ctx);
    }
  }

  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    // taken whether or not it's running, so what was sent before it started isn't shown when it does
    let change = self.hub.take_machine_preview();
    if !Self::is_running(ctx) {
      self.clear(ctx);
      return;
    }
    match change {
      Some(MachinePreview::Show(preview)) => self.show(preview, ctx),
      Some(MachinePreview::Clear) => self.clear(ctx),
      None => {}
    }
  }
}

/// What the scene editor last asked the machine to show
pub(crate) enum MachinePreview {
  Show(MachineScene),
  /// Nothing: the editor closed its scene
  Clear,
}

/// A moment of a scene for the machine to show
pub(crate) struct MachineScene {
  /// With its assets. The same `Arc` as the last one while the scene hasn't changed.
  pub scene: Arc<Scene>,
  /// Seconds since the scene started, counting every cycle before
  pub time: f32,
  /// Whether its clock runs on from there
  pub playing: bool,
  pub seed: u32,
}

#[cfg(test)]
mod tests {
  use frontbox_core::testing::Scenario;
  use frontbox_pinball::*;
  use frontbox_scene::SceneSystem;

  use super::*;
  use crate::protocol::SceneSource;

  const TROUGH: [&str; 2] = ["trough_1", "trough_2"];
  const EJECT: &str = "trough_eject";
  const START: &str = "start";
  const LED_TEST: &str = "LED Test";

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

  /// Another utility, to be in the way
  struct LedTest;

  impl System for LedTest {
    fn on_spawn(&mut self, ctx: &SystemContext) {
      ctx.register_activity(Activity::Utility(LED_TEST));
    }
  }

  fn start() -> (Scenario, ConsoleHub) {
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
    let hub = ConsoleHub::new();
    app
      .system(SceneSystem::new())
      .system(StandardBallManager::builder(TROUGH, EJECT).build())
      .system(MachineCoordinator::new("Standard"))
      .system(CompetitiveGame::new(2, vec![], SwitchQ::name(START)))
      .system(LedTest)
      .system(EditorPreviewSystem::new(hub.clone()));
    (Scenario::new(app).closed(TROUGH).start(), hub)
  }

  fn scene(duration: f32) -> SceneSource {
    SceneSource::Ron(format!(
      "Scene(version: 2, timing: (duration: {duration}, cycle: Times(3)), layers: [])"
    ))
  }

  fn show(hub: &ConsoleHub, source: SceneSource, time: f32, cycle: Option<u32>, playing: bool) {
    tokio::runtime::Runtime::new()
      .unwrap()
      .block_on(hub.show_on_machine(source, time, cycle, 7, playing));
  }

  fn turn(s: &mut Scenario, on: bool) {
    s.act(|ctx| ctx.config.set(&EDITOR_PREVIEW, on));
    s.advance(Duration::ZERO);
  }

  fn running(s: &mut Scenario) -> Option<Activity> {
    s.act(|ctx| ctx.states.get::<MachineActivity>().running)
  }

  /// The time and seed of each playback shown
  fn shown(s: &mut Scenario) -> Vec<(f32, u32)> {
    s.act(|ctx| {
      let scenes = ctx.systems.get::<SceneSystem>().unwrap();
      scenes
        .shown()
        .map(|(_, playback)| (playback.moment().time, playback.moment().playback_seed))
        .collect()
    })
  }

  #[test]
  fn the_config_turns_it_on_and_off() {
    let (mut s, _hub) = start();
    assert_eq!(running(&mut s), None);
    turn(&mut s, true);
    assert_eq!(
      running(&mut s),
      Some(Activity::Utility(EDITOR_PREVIEW_ACTIVITY))
    );
    turn(&mut s, false);
    assert_eq!(running(&mut s), None);
  }

  #[test]
  fn it_cant_be_turned_on_while_something_else_runs() {
    let (mut s, _hub) = start();
    assert!(s.act(|ctx| ctx.select_activity(LED_TEST)));
    turn(&mut s, true);
    assert_eq!(running(&mut s), Some(Activity::Utility(LED_TEST)));
    assert!(!s.act(|ctx| EDITOR_PREVIEW.get(ctx)), "back to off");
  }

  #[test]
  fn the_machine_holds_the_moment_the_editor_is_at() {
    let (mut s, hub) = start();
    turn(&mut s, true);
    show(&hub, scene(1.0), 0.25, Some(2), false);
    s.advance(Duration::from_millis(100));
    assert_eq!(shown(&mut s), [(2.25, 7)]);
    s.advance(Duration::from_millis(100));
    assert_eq!(shown(&mut s), [(2.25, 7)], "held there");

    show(&hub, scene(1.0), 0.5, None, false);
    s.advance(Duration::from_millis(100));
    assert_eq!(shown(&mut s), [(1.5, 7)], "out of a play, it's a cycle in");
  }

  #[test]
  fn it_plays_on_from_where_the_editor_plays_from() {
    let (mut s, hub) = start();
    turn(&mut s, true);
    show(&hub, scene(1.0), 0.5, Some(0), true);
    s.advance(Duration::from_millis(100));
    let [(first, _)] = shown(&mut s)[..] else {
      panic!("one scene is shown");
    };
    s.advance(Duration::from_millis(200));
    let [(second, _)] = shown(&mut s)[..] else {
      panic!("one scene is shown");
    };
    assert!(first >= 0.5 && second > first, "{first} then {second}");
  }

  #[test]
  fn an_edit_takes_the_place_of_the_scene_before_it() {
    let (mut s, hub) = start();
    turn(&mut s, true);
    show(&hub, scene(1.0), 0.25, Some(0), false);
    s.advance(Duration::from_millis(100));
    show(&hub, scene(2.0), 0.25, Some(1), false);
    s.advance(Duration::from_millis(100));
    assert_eq!(shown(&mut s), [(2.25, 7)]);

    show(
      &hub,
      SceneSource::Ron("not a scene".into()),
      0.0,
      None,
      false,
    );
    s.advance(Duration::from_millis(100));
    assert_eq!(shown(&mut s), [(2.25, 7)], "the last good one stays");
  }

  #[test]
  fn nothing_is_shown_unless_its_running() {
    let (mut s, hub) = start();
    show(&hub, scene(1.0), 0.25, Some(0), false);
    s.advance(Duration::from_millis(100));
    assert!(shown(&mut s).is_empty());
    turn(&mut s, true);
    s.advance(Duration::from_millis(100));
    assert!(shown(&mut s).is_empty(), "what was sent before isn't kept");

    show(&hub, scene(1.0), 0.25, Some(0), false);
    s.advance(Duration::from_millis(100));
    assert_eq!(shown(&mut s).len(), 1);
    turn(&mut s, false);
    s.advance(Duration::from_millis(100));
    assert!(shown(&mut s).is_empty(), "it goes when the preview ends");
  }

  #[test]
  fn the_editor_can_take_its_scene_off() {
    let (mut s, hub) = start();
    turn(&mut s, true);
    show(&hub, scene(1.0), 0.25, Some(0), false);
    s.advance(Duration::from_millis(100));
    hub.clear_machine_preview();
    s.advance(Duration::from_millis(100));
    assert!(shown(&mut s).is_empty());
  }
}
