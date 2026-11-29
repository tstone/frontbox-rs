use std::collections::HashMap;
use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_gfx::scene::{
  ColorAdjust, Fill, FillNode, ImageSize, Key, Keyframes, LoadedScene, Prop, Transform, Variables,
};
use frontbox_scene::prelude::*;

/// The frame drawn round the pages, unless the carousel is given another
pub const CAROUSEL_SCENE: &str = "frontbox/128x32/carousel.scene";

/// The layer in the frame that pages are drawn in place of
const PAGE_LAYER: &str = "Page";
const LEFT_PRESSED_LAYER: &str = "Left Pressed";
const RIGHT_PRESSED_LAYER: &str = "Right Pressed";

/// Seconds a turn takes when the frame has no timing to say
const TURN_TIME: f32 = 0.3;
/// Seconds the frame plays once it's up, for the pages' clocks to run on. Far longer than a page is ever shown.
const PLAYS_FOR: f32 = 24.0 * 60.0 * 60.0;
/// The prism's sides, so a page turning off goes a quarter of the way round
const FACES: f32 = 4.0;
/// How bright a page is edge-on, as it turns away from the front
const EDGE_ON_BRIGHTNESS: f32 = 0.2;

/// Pages on the faces of a prism on the DMD, one shown at a time in a frame with an arrow at each edge. Turning to
/// another page rotates the one shown off to one side and the new one round from the other, as if the prism turned,
/// with the arrow on the side it came from pressed. Each page is a scene of its own, which plays on through the turn.
///
/// The frame is `frontbox/128x32/carousel.scene`, or any scene with a layer named `Page`. Pages are drawn where that
/// layer is, among the frame's other layers in its place, each at [`DmdCarousel::page_size`]. A layer named
/// `Left Pressed` is shown while a page turns in from the left, and `Right Pressed` from the right, and the turn takes
/// one cycle of the frame, both timed from the start of the turn. The frame's `arrows` variable is set by
/// [`DmdCarousel::show_arrows`].
///
/// It isn't a system: the system that draws the screen owns one, and shows it with the system's own context. It opens
/// each scene the first time it's shown.
///
/// ```rust,ignore
/// let mut carousel = DmdCarousel::new().z(3);
/// carousel.show(CarouselPage::new("dmd/modes/first.scene"), ctx);
/// // the right flipper: the next page comes round from the right
/// carousel.turn_to(CarouselPage::new("dmd/modes/second.scene").variable("color", Rgba::red()), Side::Right, ctx);
/// ```
#[derive(Debug, Clone)]
pub struct DmdCarousel {
  frame_name: String,
  z: i8,
  page_size: (u32, u32),
  pages_start_once_turned: bool,
  arrows: bool,
  /// Opened the first time it's shown
  frame: Option<Frame>,
  /// Each page scene by name, opened the first time it's shown
  pages: HashMap<String, LoadedScene>,
  shown: Option<Shown>,
}

impl DmdCarousel {
  pub fn new() -> Self {
    Self {
      frame_name: CAROUSEL_SCENE.into(),
      z: 0,
      page_size: (116, 32),
      pages_start_once_turned: false,
      arrows: true,
      frame: None,
      pages: HashMap::new(),
      shown: None,
    }
  }

  /// Draws the pages in scene `name` in place of the bundled frame
  pub fn frame(mut self, name: impl Into<String>) -> Self {
    self.frame_name = name.into();
    self
  }

  /// Draws everything at `z` among everything else on the display. 0 unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// The size each page is drawn at, centered in the frame's `Page` layer and cut off at its edges. 116 by 32 unless
  /// this says otherwise, to fit between the bundled frame's arrows.
  pub fn page_size(mut self, width: u32, height: u32) -> Self {
    self.page_size = (width, height);
    self
  }

  /// Starts a page that turns in from the top once it's all the way round, rather than playing as it turns. A page
  /// shown without turning starts straight away either way.
  pub fn pages_start_once_turned(mut self) -> Self {
    self.pages_start_once_turned = true;
    self
  }

  /// Whether the arrows are shown, from the next page shown or turned to. They are unless this says otherwise; with one
  /// page, there's nowhere for them to go.
  pub fn show_arrows(&mut self, shown: bool) {
    self.arrows = shown;
  }

  /// Shows `page` without turning, in place of anything that's shown
  pub fn show(&mut self, page: CarouselPage, ctx: &SystemContext) {
    self.put_up(page, None, ctx);
  }

  /// Turns to `page`, which comes round from `from` as the page that's shown goes off the other way. With nothing shown,
  /// it's shown without turning.
  pub fn turn_to(&mut self, page: CarouselPage, from: Side, ctx: &SystemContext) {
    let from = self.shown.is_some().then_some(from);
    self.put_up(page, from, ctx);
  }

  /// Takes the carousel off the display
  pub fn clear(&mut self, ctx: &SystemContext) {
    if let Some(shown) = self.shown.take() {
      ctx
        .systems
        .with::<SceneSystem, _>(|scenes| scenes.remove(shown.id));
    }
  }

  /// Whether a page is up
  pub fn is_shown(&self) -> bool {
    self.shown.is_some()
  }

  /// The page that's up, or the one being turned to
  pub fn page(&self) -> Option<&CarouselPage> {
    self.shown.as_ref().map(|shown| &shown.page)
  }

  fn put_up(&mut self, page: CarouselPage, from: Option<Side>, ctx: &SystemContext) {
    if !self.open_frame(ctx) {
      return;
    }
    let (Some(incoming), Some(frame)) = (self.opened_page(&page.scene, ctx), &self.frame) else {
      return;
    };
    let turn_time = frame.turn_time;
    let start = match from.is_some() && self.pages_start_once_turned {
      true => -turn_time,
      false => 0.0,
    };
    let incoming = Slot {
      name: "incoming",
      page: &page,
      scene: incoming,
      start,
    };

    // the page going off keeps its clock, from where it's got to now
    let outgoing = match (from, &self.shown) {
      (Some(_), Some(shown)) => {
        let elapsed = ctx.systems.with::<SceneSystem, _>(|scenes| {
          scenes
            .playback(shown.id)
            .map(|playback| playback.moment().time)
        });
        let scene = self.pages.get(&shown.page.scene).cloned();
        scene.map(|scene| Slot {
          name: "outgoing",
          page: &shown.page,
          scene,
          start: shown.page_start + elapsed.flatten().unwrap_or(0.0),
        })
      }
      _ => None,
    };

    let scene = self.build(frame, &incoming, outgoing.as_ref(), from);
    let playable = PlayableScene::new(scene);
    let replaced = self.shown.as_ref().map(|shown| shown.id);
    let id = ctx.systems.with::<SceneSystem, _>(|scenes| {
      let id = scenes.start(ctx.id(), &playable);
      // removed in the same tick the new one starts, so nothing shows through between them
      if let Some(replaced) = replaced {
        scenes.remove(replaced);
      }
      id
    });
    let Some(id) = id else {
      log::error!(target: "frontbox::widgets", "SceneSystem not running.");
      return;
    };
    self.shown = Some(Shown {
      id,
      page,
      page_start: start,
    });
  }

  /// The frame with the pages in its `Page` layer's place, playing on long enough for the pages' clocks
  fn build(
    &self,
    frame: &Frame,
    incoming: &Slot,
    outgoing: Option<&Slot>,
    from: Option<Side>,
  ) -> Scene {
    let mut scene = frame.scene.clone();
    scene.timing = Some(Timing::new(PLAYS_FOR, Cycle::Once).end(EndBehavior::Hold));
    scene
      .variables
      .insert("arrows".into(), Value::Bool(self.arrows));

    let pressed = from.map(|from| match from {
      Side::Left => LEFT_PRESSED_LAYER,
      Side::Right => RIGHT_PRESSED_LAYER,
    });
    // turning positive takes a page off to the right
    let away = match from {
      Some(Side::Left) => 90.0,
      _ => -90.0,
    };

    let mut layers = Vec::new();
    for layer in &frame.scene.layers {
      match layer_name(layer) {
        Some(PAGE_LAYER) => {
          if let Some(outgoing) = outgoing {
            layers.push(self.page_layer(layer, outgoing, Some((0.0, away)), frame.turn_time));
          }
          let turn = from.map(|_| (-away, 0.0));
          layers.push(self.page_layer(layer, incoming, turn, frame.turn_time));
        }
        Some(name @ (LEFT_PRESSED_LAYER | RIGHT_PRESSED_LAYER)) if Some(name) != pressed => {}
        _ => layers.push(layer.clone()),
      }
    }
    scene.layers = layers;

    for slot in [Some(incoming), outgoing].into_iter().flatten() {
      for (name, value) in &slot.page.variables {
        scene.variables.insert(slot.variable(name), value.clone());
      }
      scene
        .assets
        .insert_scene(slot.page.scene.clone(), slot.scene.clone());
    }
    scene
  }

  /// `page_layer` from the frame drawing the page in `slot`, turning from one angle to another over `turn_time`
  fn page_layer(
    &self,
    page_layer: &SceneLayer,
    slot: &Slot,
    turn: Option<(f32, f32)>,
    turn_time: f32,
  ) -> SceneLayer {
    let (width, height) = self.page_size;
    let variables = slot
      .page
      .variables
      .keys()
      .map(|name| (name.clone(), slot.variable(name)))
      .collect();
    let mut fill = Fill::new(FillNode::Scene {
      name: slot.page.scene.clone(),
      width,
      height,
      start: Some(Prop::Fixed(slot.start)),
      variables,
      size: ImageSize::Native,
    });
    if let Some((from, to)) = turn {
      let brightness = |angle: f32| match angle == 0.0 {
        true => 1.0,
        false => EDGE_ON_BRIGHTNESS,
      };
      fill = fill
        .transform(Transform::Prism {
          turn: turned(from, to, turn_time),
          faces: Prop::Fixed(FACES),
        })
        .adjust(ColorAdjust::Brightness(turned(
          brightness(from),
          brightness(to),
          turn_time,
        )));
    }

    let mut layer = page_layer.clone();
    if let Some(layer) = layer.layer_mut() {
      layer.name = Some(format!("{} page", slot.name));
      layer.fill = fill;
    }
    layer
  }

  /// Opens the frame, unless it's open already. False if it can't be.
  fn open_frame(&mut self, ctx: &SystemContext) -> bool {
    if self.frame.is_none() {
      let Some(mut scene) = open(&ctx.resources, &self.frame_name) else {
        return false;
      };
      if !scene
        .layers
        .iter()
        .any(|layer| layer_name(layer) == Some(PAGE_LAYER))
      {
        log::error!(
          target: "frontbox::widgets",
          "{} has no layer named {PAGE_LAYER} to draw the carousel's pages in",
          self.frame_name
        );
        return false;
      }
      scene
        .layers
        .iter_mut()
        .filter_map(SceneLayer::as_display_mut)
        .for_each(|layer| layer.z = self.z);
      let turn_time = scene.timing.map_or(TURN_TIME, |timing| timing.duration);
      self.frame = Some(Frame { scene, turn_time });
    }
    true
  }

  fn opened_page(&mut self, name: &str, ctx: &SystemContext) -> Option<LoadedScene> {
    if !self.pages.contains_key(name) {
      let scene = open(&ctx.resources, name)?;
      self
        .pages
        .insert(name.into(), LoadedScene::new(Arc::new(scene)));
    }
    self.pages.get(name).cloned()
  }
}

impl Default for DmdCarousel {
  fn default() -> Self {
    Self::new()
  }
}

/// A page of a [`DmdCarousel`]: a scene, and the variables it's shown with
#[derive(Debug, Clone, PartialEq)]
pub struct CarouselPage {
  scene: String,
  variables: Variables,
}

impl CarouselPage {
  pub fn new(scene: impl Into<String>) -> Self {
    Self {
      scene: scene.into(),
      variables: Variables::new(),
    }
  }

  /// Sets one of the scene's variables for as long as this page is up
  pub fn variable(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
    self.variables.insert(name.into(), value.into());
    self
  }

  pub fn scene(&self) -> &str {
    &self.scene
  }
}

/// A side of the display, that a page comes round from
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
  Left,
  Right,
}

#[derive(Debug, Clone)]
struct Frame {
  scene: Scene,
  /// Seconds
  turn_time: f32,
}

/// What the carousel has up
#[derive(Debug, Clone)]
struct Shown {
  id: PlaybackId,
  page: CarouselPage,
  /// Seconds into the page when its playback started
  page_start: f32,
}

/// One of the pages drawn while turning
struct Slot<'a> {
  /// What its layer and variables are called in the scene that's played
  name: &'static str,
  page: &'a CarouselPage,
  scene: LoadedScene,
  /// Seconds into the page when the playback starts
  start: f32,
}

impl Slot<'_> {
  /// What the page's variable `name` is called in the scene that's played
  fn variable(&self, name: &str) -> String {
    format!("{}/{name}", self.name)
  }
}

fn layer_name(layer: &SceneLayer) -> Option<&str> {
  layer.layer()?.name.as_deref()
}

/// From `from` to `to` over the turn, held at `to` after
fn turned(from: f32, to: f32, turn_time: f32) -> Prop<f32> {
  Prop::Keyframes(Keyframes::new(
    vec![
      Key::new(0.0, from, Curve::Linear),
      Key::new(turn_time, to, Curve::EaseInOut),
    ],
    Cycle::Once,
  ))
}

fn open(resources: &Resources, name: &str) -> Option<Scene> {
  match Scene::open(resources, name) {
    Ok(scene) => Some(scene),
    Err(error) => {
      log::error!(
        target: "frontbox::widgets",
        "Couldn't open {name}: {error}{}",
        frontbox_display::bundle_hint(name)
      );
      None
    }
  }
}

#[cfg(test)]
mod tests {
  use frontbox_gfx::scene::NestedScene;

  use super::*;

  const RED: &str = "pages/red.scene";
  const BLUE: &str = "pages/blue.scene";
  const PAINTED: &str = "pages/painted.scene";
  /// Red, then blue from a second in
  const CHANGING: &str = "pages/changing.scene";

  fn context() -> TestContext {
    let mut resources = Resources::without_folder();
    frontbox_display::add_bundle(&mut resources);
    let solid = |color: &str| {
      format!(
        r#"Scene(version: 2, layers: [Display(display: "Dmd", layer: (fill: (base: Solid({color}))))])"#
      )
    };
    resources.add::<Scenes>(RED, solid("Fixed(255, 0, 0, 255)"));
    resources.add::<Scenes>(BLUE, solid("Fixed(0, 0, 255, 255)"));
    resources.add::<Scenes>(
      PAINTED,
      r#"Scene(
        version: 2,
        variables: {"color": Color(0, 0, 0, 255)},
        layers: [Display(display: "Dmd", layer: (fill: (base: Solid(Variable("color")))))],
      )"#
        .into(),
    );
    resources.add::<Scenes>(
      CHANGING,
      r#"Scene(
        version: 2,
        timing: (duration: 2.0, end: Hold),
        layers: [Display(display: "Dmd", layer: (fill: (base: Solid(Keyframes(keys: [
          (at: 0.99, value: (255, 0, 0, 255)),
          (at: 1.0, value: (0, 0, 255, 255)),
        ])))))],
      )"#
        .into(),
    );

    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.set_resources(resources);
    context
  }

  /// The DMD as the carousel has it `time` seconds into what it's playing
  fn drawn(carousel: &DmdCarousel, context: &TestContext, time: f32) -> RgbaImage {
    let id = carousel.shown.as_ref().unwrap().id;
    let ctx = context.sys_ctx();
    let scene = ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.playback(id).unwrap().scene().clone())
      .unwrap();
    scene.draw(128, 32, time, 0, &Variables::new())
  }

  fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    [r, g, b]
  }

  fn layer_names(carousel: &DmdCarousel, context: &TestContext) -> Vec<String> {
    let id = carousel.shown.as_ref().unwrap().id;
    let ctx = context.sys_ctx();
    ctx
      .systems
      .with::<SceneSystem, _>(|scenes| {
        let scene = scenes.playback(id).unwrap().scene();
        let names = scene.layers.iter().filter_map(layer_name);
        names.map(String::from).collect()
      })
      .unwrap()
  }

  fn seek(carousel: &DmdCarousel, context: &TestContext, seconds: f32) {
    let id = carousel.shown.as_ref().unwrap().id;
    let ctx = context.sys_ctx();
    ctx.systems.with::<SceneSystem, _>(|scenes| {
      scenes
        .playback(id)
        .unwrap()
        .seek(Duration::from_secs_f32(seconds))
    });
  }

  #[test]
  fn a_page_is_drawn_between_the_arrows() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());

    let image = drawn(&carousel, &context, 0.0);
    assert_eq!(pixel(&image, 64, 16), [255, 0, 0]);
    assert_eq!(pixel(&image, 6, 16), [255, 0, 0]);
    assert_eq!(pixel(&image, 121, 16), [255, 0, 0]);
    // the strips at the edges are the frame's, with an arrow in each
    assert_eq!(pixel(&image, 5, 16), [0, 0, 0]);
    assert_eq!(pixel(&image, 122, 16), [0, 0, 0]);
    assert_ne!(pixel(&image, 3, 16), [0, 0, 0]);
    assert_ne!(pixel(&image, 124, 16), [0, 0, 0]);
    assert_eq!(pixel(&image, 3, 2), [0, 0, 0]);
  }

  #[test]
  fn showing_another_page_replaces_the_one_up() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    let first = carousel.shown.as_ref().unwrap().id;
    carousel.show(CarouselPage::new(BLUE), &context.sys_ctx());

    let ctx = context.sys_ctx();
    let still_there = ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.contains(first))
      .unwrap();
    assert!(!still_there);
    assert_eq!(pixel(&drawn(&carousel, &context, 0.0), 64, 16), [0, 0, 255]);
  }

  #[test]
  fn turning_from_the_right_takes_the_page_up_off_to_the_left() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    carousel.turn_to(CarouselPage::new(BLUE), Side::Right, &context.sys_ctx());

    let start = drawn(&carousel, &context, 0.0);
    assert_eq!(pixel(&start, 64, 16), [255, 0, 0]);

    // halfway, the edge between them is in the middle, the old page on the left and the new on the right
    let halfway = drawn(&carousel, &context, 0.15);
    let [r, _, b] = pixel(&halfway, 40, 16);
    assert!(r > 0 && b == 0, "{:?}", pixel(&halfway, 40, 16));
    let [r, _, b] = pixel(&halfway, 88, 16);
    assert!(b > 0 && r == 0, "{:?}", pixel(&halfway, 88, 16));

    let turned = drawn(&carousel, &context, 0.3);
    assert_eq!(pixel(&turned, 64, 16), [0, 0, 255]);
    assert_eq!(pixel(&turned, 6, 16), [0, 0, 255]);
    assert_eq!(pixel(&turned, 121, 16), [0, 0, 255]);
  }

  #[test]
  fn turning_from_the_left_takes_the_page_up_off_to_the_right() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    carousel.turn_to(CarouselPage::new(BLUE), Side::Left, &context.sys_ctx());

    let halfway = drawn(&carousel, &context, 0.15);
    let [r, _, b] = pixel(&halfway, 40, 16);
    assert!(b > 0 && r == 0, "{:?}", pixel(&halfway, 40, 16));
    let [r, _, b] = pixel(&halfway, 88, 16);
    assert!(r > 0 && b == 0, "{:?}", pixel(&halfway, 88, 16));
  }

  #[test]
  fn only_the_arrow_on_the_side_the_page_comes_from_is_pressed() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    let names = layer_names(&carousel, &context);
    assert!(
      !names.iter().any(|name| name.ends_with("Pressed")),
      "{names:?}"
    );

    carousel.turn_to(CarouselPage::new(BLUE), Side::Right, &context.sys_ctx());
    let names = layer_names(&carousel, &context);
    assert!(names.contains(&RIGHT_PRESSED_LAYER.to_string()));
    assert!(!names.contains(&LEFT_PRESSED_LAYER.to_string()));
    assert!(names.contains(&"outgoing page".to_string()));
  }

  #[test]
  fn turning_with_nothing_up_shows_the_page() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.turn_to(CarouselPage::new(BLUE), Side::Right, &context.sys_ctx());

    let names = layer_names(&carousel, &context);
    assert!(!names.contains(&"outgoing page".to_string()), "{names:?}");
    assert_eq!(pixel(&drawn(&carousel, &context, 0.0), 64, 16), [0, 0, 255]);
  }

  #[test]
  fn the_page_going_off_plays_on_from_where_it_was() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(CHANGING), &context.sys_ctx());
    assert_eq!(pixel(&drawn(&carousel, &context, 0.5), 64, 16), [255, 0, 0]);

    // a second and a half in it has changed, and it hasn't gone back to the start for turning away
    seek(&carousel, &context, 1.5);
    carousel.turn_to(CarouselPage::new(RED), Side::Left, &context.sys_ctx());
    let [r, _, b] = pixel(&drawn(&carousel, &context, 0.05), 100, 16);
    assert!(b > 0 && r == 0, "{:?}", [r, b]);
  }

  #[test]
  fn a_page_turned_to_plays_as_it_turns_unless_it_waits() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    carousel.turn_to(CarouselPage::new(CHANGING), Side::Right, &context.sys_ctx());
    // a second in, plus the turn
    assert_eq!(pixel(&drawn(&carousel, &context, 1.0), 64, 16), [0, 0, 255]);

    let mut waiting = DmdCarousel::new().pages_start_once_turned();
    waiting.show(CarouselPage::new(RED), &context.sys_ctx());
    waiting.turn_to(CarouselPage::new(CHANGING), Side::Right, &context.sys_ctx());
    assert_eq!(pixel(&drawn(&waiting, &context, 1.0), 64, 16), [255, 0, 0]);
    assert_eq!(pixel(&drawn(&waiting, &context, 1.31), 64, 16), [0, 0, 255]);
  }

  #[test]
  fn each_page_has_its_own_variables() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    let painted = |color: Rgba<u8>| CarouselPage::new(PAINTED).variable("color", color);
    carousel.show(painted(Rgba([0, 255, 0, 255])), &context.sys_ctx());
    assert_eq!(pixel(&drawn(&carousel, &context, 0.0), 64, 16), [0, 255, 0]);

    carousel.turn_to(
      painted(Rgba([255, 0, 255, 255])),
      Side::Right,
      &context.sys_ctx(),
    );
    let halfway = drawn(&carousel, &context, 0.15);
    let [r, g, b] = pixel(&halfway, 40, 16);
    assert!(g > 0 && r == 0 && b == 0, "{:?}", [r, g, b]);
    let [r, g, b] = pixel(&halfway, 88, 16);
    assert!(r > 0 && b > 0 && g == 0, "{:?}", [r, g, b]);
  }

  #[test]
  fn the_arrows_can_be_left_off() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show_arrows(false);
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    assert_eq!(pixel(&drawn(&carousel, &context, 0.0), 3, 16), [0, 0, 0]);
  }

  #[test]
  fn clearing_takes_it_off() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new(RED), &context.sys_ctx());
    let id = carousel.shown.as_ref().unwrap().id;
    carousel.clear(&context.sys_ctx());

    assert!(!carousel.is_shown());
    let ctx = context.sys_ctx();
    let held = ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.contains(id));
    assert_eq!(held, Some(false));
  }

  #[test]
  fn a_missing_page_shows_nothing() {
    let context = context();
    let mut carousel = DmdCarousel::new();
    carousel.show(CarouselPage::new("pages/missing.scene"), &context.sys_ctx());
    assert!(!carousel.is_shown());
  }
}
