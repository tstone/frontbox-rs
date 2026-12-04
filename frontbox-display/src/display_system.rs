use std::collections::HashSet;
use std::sync::mpsc;

use frontbox_core::prelude::*;
use frontbox_gfx::layout::Grid;
use frontbox_gfx::prelude::*;
use frontbox_gfx::scene::{Sample, Surface};
use frontbox_scene::{DisplayLayer, DrawStep, FORCE_PALETTE, ForcedPalette, Playback, SceneSystem};
use image::Rgb;

use crate::display_manager::{DeviceFrame, DisplayManager};
use crate::{DeviceOutput, DisplayDefinition, DisplayMirror, DisplaySize};

/// Draws the `Display` layers of the scenes the [`SceneSystem`] is playing, on the displays added to it. Each display
/// shows the layers that name it, by `z` and then in the order their playbacks started, and is sent a frame only when
/// it changes. While [`FORCE_PALETTE`] forces the game's palette on displays, each pixel is
/// sent as the palette's nearest color.
///
/// ```rust,ignore
/// app.system(DisplaySystem::new().display(DisplayDefinition::new("Dmd", Pin2Dmd::new(128, 32, PanelType::Rgb))));
/// ```
pub struct DisplaySystem {
  displays: Vec<Display>,
  /// Displays that scenes have layers for but weren't added, so each is only warned about once
  unknown: HashSet<String>,
  /// The game's palette, while [`FORCE_PALETTE`] forces it on displays
  forced: ForcedPalette,
}

impl DisplaySystem {
  pub fn new() -> Self {
    Self {
      displays: Vec::new(),
      unknown: HashSet::new(),
      forced: ForcedPalette::new(),
    }
  }

  /// Adds a display. A second display with the same name takes the place of the first.
  pub fn display(mut self, definition: DisplayDefinition) -> Self {
    if self
      .displays
      .iter()
      .any(|display| display.name == definition.name)
    {
      log::warn!(target: "frontbox::display", "🖥️ {} was added twice; the last one wins", definition.name);
      self
        .displays
        .retain(|display| display.name != definition.name);
    }
    self.displays.push(Display::new(definition));
    self
  }

  /// Each display's layers among the playbacks the `SceneSystem` shows, in the order they're drawn
  fn layers<'a>(&mut self, scenes: &'a SceneSystem) -> Vec<Vec<Drawn<'a>>> {
    let mut layers: Vec<Vec<_>> = self.displays.iter().map(|_| Vec::new()).collect();
    let all = scenes.shown().flat_map(|(_, playback)| {
      let scene = playback.scene();
      scene.draw_order().into_iter().filter_map(move |step| {
        let layer = scene.layers.get(step.layer)?.as_display()?;
        Some(Drawn {
          playback,
          layer,
          z: scene.step_z(step).unwrap_or(layer.z),
          step,
        })
      })
    });
    for drawn in all {
      let layer = drawn.layer;
      match self
        .displays
        .iter()
        .position(|display| display.name == layer.display)
      {
        Some(index) => layers[index].push(drawn),
        None => {
          if self.unknown.insert(layer.display.clone()) {
            log::warn!(target: "frontbox::display", "🖥️ A scene has a layer for {}, which isn't a display that was added", layer.display);
          }
        }
      }
    }
    // stable, so on the same z, playbacks stay in the order they started and layers in the order their scene has them
    layers
      .iter_mut()
      .for_each(|layers| layers.sort_by_key(|drawn| drawn.z));
    layers
  }
}

impl Default for DisplaySystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for DisplaySystem {
  fn requires(requires: &mut Requires<Self>) {
    requires.system::<SceneSystem>();
  }

  fn description() -> Option<&'static str> {
    Some("Draws the scenes that are playing onto the displays, such as the DMD")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    for display in &mut self.displays {
      display
        .mirrors
        .iter_mut()
        .for_each(|mirror| mirror.attach(&display.name, display.size));
      let Some(manager) = display.manager.take() else {
        continue;
      };
      if ctx.platform == PlatformKind::Virtual {
        log::info!(target: "frontbox::display", "🖥️ On a virtual platform, so {} isn't opened", display.name);
        continue;
      }
      if let Err(e) = std::thread::Builder::new()
        .name(format!("display {}", display.name))
        .spawn(move || manager.run())
      {
        log::error!(target: "frontbox::display", "🖥️ Couldn't start the thread for {}: {}", display.name, e);
      }
    }
  }

  fn on_despawn(&mut self, _ctx: &SystemContext) {
    for display in &mut self.displays {
      let output = display.last_output.clone();
      display.show(vec![Rgb([0, 0, 0]); display.size.pixels()], output);
    }
  }

  fn on_render(&mut self, ctx: &SystemContext) {
    let Some(scenes) = ctx.systems.get::<SceneSystem>() else {
      return;
    };
    let layers = self.layers(&scenes);
    let forced = ctx.config.get(&FORCE_PALETTE).displays();
    self.forced.refresh(forced, &ctx.resources);
    for (display, layers) in self.displays.iter_mut().zip(layers) {
      let mut frame = display.draw(&layers);
      if let Some(snap) = self.forced.snap() {
        frame
          .iter_mut()
          .for_each(|Rgb(color)| *color = snap.snap(*color));
      }
      let output = display.output(ctx);
      display.show(frame, output);
    }
  }
}

/// A display added to the [`DisplaySystem`], and what it last showed
struct Display {
  name: String,
  size: DisplaySize,
  /// Where each pixel is sampled, row-major from the top left
  samples: Vec<Sample>,
  /// Drawn into each frame, so a frame's layers don't need a buffer of their own
  pixels: Vec<Rgba<u8>>,
  /// Where a scene's layers at one z are drawn first when one of them is a mask, so it only masks that scene's layers
  scene_pixels: Vec<Rgba<u8>>,
  /// The last frame sent, so an unchanged one isn't sent again. Empty until the first.
  last_frame: Vec<Rgb<u8>>,
  /// Applied by the device, so its frames go out as it shows them
  correction: Option<ColorCorrection>,
  /// The device's settings, from its `configs`
  configs: Vec<ConfigDefinition>,
  /// How the last frame was sent, so a change in its correction or settings sends the frame again
  last_output: DeviceOutput,
  device: mpsc::Sender<DeviceFrame>,
  /// Until the system spawns and starts it on its own thread
  manager: Option<DisplayManager>,
  mirrors: Vec<Box<dyn DisplayMirror>>,
}

impl Display {
  fn new(definition: DisplayDefinition) -> Self {
    let DisplayDefinition {
      name,
      size,
      device,
      hard_edges,
      mirrors,
      correction,
      configs,
    } = definition;
    let (width, height) = (size.width as usize, size.height as usize);
    let grid = Grid::new(width, height, Vec2::new(width as f32, height as f32));
    // a sample with no radius is either in a shape or out of it
    let samples = grid
      .samples()
      .map(|at| {
        if hard_edges {
          Sample::new(at.pos, 0.0)
        } else {
          at
        }
      })
      .collect();
    let (tx, rx) = mpsc::channel();
    Self {
      manager: Some(DisplayManager::new(name.clone(), device, rx)),
      name,
      size,
      samples,
      pixels: vec![Rgba([0, 0, 0, 0]); size.pixels()],
      scene_pixels: vec![Rgba([0, 0, 0, 0]); size.pixels()],
      last_frame: Vec::new(),
      correction,
      configs,
      last_output: DeviceOutput::default(),
      device: tx,
      mirrors,
    }
  }

  /// `layers` over black, bottom first
  fn draw(&mut self, layers: &[Drawn]) -> Vec<Rgb<u8>> {
    self.pixels.fill(Rgba([0, 0, 0, 0]));
    let size = Vec2::new(self.size.width as f32, self.size.height as f32);
    let same_scene_and_z =
      |a: &Drawn, b: &Drawn| std::ptr::eq(a.playback, b.playback) && a.z == b.z;
    for run in layers.chunk_by(same_scene_and_z) {
      if run.iter().any(|drawn| drawn.layer.layer.mask) {
        self.scene_pixels.fill(Rgba([0, 0, 0, 0]));
        draw_layers(run, &self.samples, size, &mut self.scene_pixels);
        for (pixel, color) in self.pixels.iter_mut().zip(&self.scene_pixels) {
          *pixel = color.composite_over(*pixel);
        }
      } else {
        draw_layers(run, &self.samples, size, &mut self.pixels);
      }
    }
    let over_black = self
      .pixels
      .iter()
      .map(|pixel| pixel.composite_over(Rgba::black()));
    over_black
      .map(|Rgba([r, g, b, _])| Rgb([r, g, b]))
      .collect()
  }

  /// How the device is to send frames now: its correction and its settings
  fn output(&self, ctx: &SystemContext) -> DeviceOutput {
    DeviceOutput {
      correction: self
        .correction
        .as_ref()
        .map_or(ColorCorrectionValues::NONE, |correction| {
          correction.resolve(&ctx.config)
        }),
      settings: self
        .configs
        .iter()
        .map(|config| ctx.config.inspect(config))
        .collect(),
    }
  }

  /// Sends `frame` to the device and mirrors, unless it's the one they already have. A changed `output` sends it to
  /// the device again, and not to the mirrors, which show it uncorrected.
  fn show(&mut self, frame: Vec<Rgb<u8>>, output: DeviceOutput) {
    let new_frame = frame != self.last_frame;
    if !new_frame && output == self.last_output {
      return;
    }
    if new_frame {
      self
        .mirrors
        .iter_mut()
        .for_each(|mirror| mirror.show(&frame));
    }
    // fails once the device's thread has gone, or on a virtual platform where it never started
    let _ = self.device.send(DeviceFrame {
      pixels: frame.clone(),
      output: output.clone(),
    });
    self.last_frame = frame;
    self.last_output = output;
  }
}

/// One step of drawing a display's layers: a layer of a playback's scene, or the part of one that goes behind another
struct Drawn<'a> {
  playback: &'a Playback,
  layer: &'a DisplayLayer,
  /// The z it's drawn at, which for a part that goes behind can be lower than its layer's
  z: i8,
  step: DrawStep,
}

/// Draws `layers` over `pixels`, each sampled at its place in `samples`
fn draw_layers(layers: &[Drawn], samples: &[Sample], size: Vec2, pixels: &mut [Rgba<u8>]) {
  let radius = samples.first().map_or(0.0, |at| at.radius);
  for drawn in layers {
    let scene = drawn.playback.scene();
    let moment = drawn.playback.moment();
    let frame = scene.frame(&moment, Surface::Area, size, None);
    let prepared = drawn.layer.layer.prepare(&frame, radius);
    let part = scene.drawn_part(drawn.step, &frame, radius);
    for (pixel, at) in pixels.iter_mut().zip(samples) {
      if part.covers(at) {
        *pixel = prepared.composite(at, *pixel);
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::{Arc, Mutex};

  use frontbox_scene::{PlayableScene, Scene};

  use crate::DisplayDevice;

  use super::*;

  /// 4 x 2, so a frame is short enough to write out
  const SIZE: DisplaySize = DisplaySize {
    width: 4,
    height: 2,
  };
  const RED: Rgb<u8> = Rgb([255, 0, 0]);
  const BLUE: Rgb<u8> = Rgb([0, 0, 255]);
  const BLACK: Rgb<u8> = Rgb([0, 0, 0]);

  struct Device;

  impl DisplayDevice for Device {
    fn size(&self) -> DisplaySize {
      SIZE
    }

    fn open(&mut self) -> Result<(), String> {
      Ok(())
    }

    fn write(&mut self, _frame: &[Rgb<u8>], _output: &DeviceOutput) -> Result<(), String> {
      Ok(())
    }
  }

  /// Keeps what it's given, for the test to read
  #[derive(Clone, Default)]
  struct Recorder {
    attached: Arc<Mutex<Option<(String, DisplaySize)>>>,
    frames: Arc<Mutex<Vec<Vec<Rgb<u8>>>>>,
  }

  impl Recorder {
    fn frames(&self) -> Vec<Vec<Rgb<u8>>> {
      self.frames.lock().unwrap().clone()
    }
  }

  impl DisplayMirror for Recorder {
    fn attach(&mut self, display: &str, size: DisplaySize) {
      *self.attached.lock().unwrap() = Some((display.into(), size));
    }

    fn show(&mut self, frame: &[Rgb<u8>]) {
      self.frames.lock().unwrap().push(frame.to_vec());
    }
  }

  fn context(definition: DisplayDefinition) -> TestContext {
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.insert_system(DisplaySystem::new().display(definition));
    context
      .sys_ctx()
      .systems
      .with::<DisplaySystem, _>(|displays| displays.on_spawn(&context.sys_ctx()));
    context
  }

  fn recorded() -> (TestContext, Recorder) {
    let recorder = Recorder::default();
    (
      context(DisplayDefinition::new("Dmd", Device).mirror(recorder.clone())),
      recorder,
    )
  }

  fn play(context: &TestContext, layers: &str) {
    let scene = Scene::load(&format!("Scene(version: 2, layers: [{layers}])")).unwrap();
    context
      .sys_ctx()
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.start(1, &PlayableScene::new(scene)));
  }

  fn render(context: &TestContext) {
    context
      .sys_ctx()
      .systems
      .with::<DisplaySystem, _>(|displays| displays.on_render(&context.sys_ctx()));
  }

  fn solid(display: &str, z: i8, (r, g, b): (u8, u8, u8)) -> String {
    format!(
      r#"Display(display: "{display}", z: {z}, layer: (fill: (base: Solid(Fixed({r}, {g}, {b}, 255)))))"#
    )
  }

  #[test]
  fn a_mirror_is_told_which_display_it_shows() {
    let (_context, recorder) = recorded();
    assert_eq!(
      *recorder.attached.lock().unwrap(),
      Some(("Dmd".into(), SIZE))
    );
  }

  #[test]
  fn a_layer_is_drawn_on_the_display_it_names() {
    let (context, recorder) = recorded();
    play(
      &context,
      &format!(
        "{}, {}",
        solid("Dmd", 0, (255, 0, 0)),
        solid("Other", 1, (0, 0, 255))
      ),
    );
    render(&context);
    assert_eq!(recorder.frames(), [vec![RED; 8]]);
  }

  #[test]
  fn nothing_playing_is_black() {
    let (context, recorder) = recorded();
    render(&context);
    assert_eq!(recorder.frames(), [vec![BLACK; 8]]);
  }

  #[test]
  fn layers_are_drawn_by_z_across_playbacks() {
    let (context, recorder) = recorded();
    play(&context, &solid("Dmd", 1, (255, 0, 0)));
    play(&context, &solid("Dmd", 0, (0, 0, 255)));
    render(&context);
    assert_eq!(recorder.frames(), [vec![RED; 8]]);
  }

  #[test]
  fn on_the_same_z_the_later_playback_is_on_top() {
    let (context, recorder) = recorded();
    play(&context, &solid("Dmd", 0, (255, 0, 0)));
    play(&context, &solid("Dmd", 0, (0, 0, 255)));
    render(&context);
    assert_eq!(recorder.frames(), [vec![BLUE; 8]]);
  }

  /// A mask on the whole display that hides everything below it
  const HIDE_ALL: &str =
    r#"Display(display: "Dmd", layer: (mask: true, fill: (base: Solid(Fixed(0, 0, 0, 0)))))"#;

  #[test]
  fn a_mask_masks_its_scenes_layers_below_it() {
    let (context, recorder) = recorded();
    play(
      &context,
      &format!("{}, {HIDE_ALL}", solid("Dmd", 0, (255, 0, 0))),
    );
    render(&context);
    assert_eq!(recorder.frames(), [vec![BLACK; 8]]);
  }

  #[test]
  fn a_mask_leaves_other_scenes_layers() {
    let (context, recorder) = recorded();
    play(&context, &solid("Dmd", 0, (255, 0, 0)));
    play(
      &context,
      &format!("{}, {HIDE_ALL}", solid("Dmd", 0, (0, 0, 255))),
    );
    render(&context);
    assert_eq!(recorder.frames(), [vec![RED; 8]]);
  }

  #[test]
  fn an_unchanged_frame_is_not_sent_again() {
    let (context, recorder) = recorded();
    play(&context, &solid("Dmd", 0, (255, 0, 0)));
    render(&context);
    render(&context);
    play(&context, &solid("Dmd", 1, (0, 0, 255)));
    render(&context);
    assert_eq!(recorder.frames(), [vec![RED; 8], vec![BLUE; 8]]);
  }

  #[test]
  fn edges_are_hard_unless_asked_otherwise() {
    // a circle whose edge passes through pixels rather than between them
    let circle = r#"Display(display: "Dmd", layer: (
      region: (base: Circle(radius: Fixed(1.3)), transform: [Translate(Fixed(2.0, 1.0))]),
      fill: (base: Solid(Fixed(255, 255, 255, 255))),
    ))"#;
    let partial = |frame: &[Rgb<u8>]| frame.iter().any(|Rgb([r, _, _])| *r != 0 && *r != 255);

    let (context, hard) = recorded();
    play(&context, circle);
    render(&context);
    assert!(!partial(&hard.frames()[0]), "{:?}", hard.frames());

    let soft = Recorder::default();
    let context = self::context(
      DisplayDefinition::new("Dmd", Device)
        .soft_edges()
        .mirror(soft.clone()),
    );
    play(&context, circle);
    render(&context);
    assert!(partial(&soft.frames()[0]), "{:?}", soft.frames());
  }

  #[test]
  fn despawning_leaves_the_display_black() {
    let (context, recorder) = recorded();
    play(&context, &solid("Dmd", 0, (255, 0, 0)));
    render(&context);
    context
      .sys_ctx()
      .systems
      .with::<DisplaySystem, _>(|displays| displays.on_despawn(&context.sys_ctx()));
    assert_eq!(recorder.frames(), [vec![RED; 8], vec![BLACK; 8]]);
  }
}
