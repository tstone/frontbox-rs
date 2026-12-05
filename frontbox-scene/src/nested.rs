use frontbox_core::prelude::Vec2;
use frontbox_gfx::layout::Grid;
use frontbox_gfx::prelude::*;
use frontbox_gfx::scene::{MusicTime, NestedScene, Sample, Surface, Variables};

use crate::{DisplayLayer, Moment, Scene, SceneLayer};

/// A scene drawn inside another, through a `Scene` fill: its display layers, whichever display they name, drawn on an
/// image as a display that size would draw them on its own
impl NestedScene for Scene {
  fn draw(
    &self,
    width: u32,
    height: u32,
    time: f32,
    playback_seed: u32,
    variables: &Variables,
    music: Option<&MusicTime>,
  ) -> RgbaImage {
    let size = Vec2::new(width as f32, height as f32);
    let samples: Vec<Sample> = Grid::new(width as usize, height as usize, size)
      .samples()
      .collect();
    let moment = Moment {
      time,
      playback_seed,
      variables,
      music,
    };
    let frame = self.frame(&moment, Surface::Area, size, None);
    let radius = samples.first().map_or(0.0, |at| at.radius);
    let mut layers: Vec<&DisplayLayer> = self
      .layers
      .iter()
      .filter_map(SceneLayer::as_display)
      .collect();
    // in order of z, and of the scene's list within one, as a display draws them
    layers.sort_by_key(|layer| layer.z);
    let mut pixels = vec![Rgba([0, 0, 0, 0]); samples.len()];
    let mut masked = Vec::new();
    for run in layers.chunk_by(|a, b| a.z == b.z) {
      // a mask masks only the layers on its own z, so a run with one is drawn on its own first
      let has_mask = run.iter().any(|layer| layer.layer.mask);
      if has_mask {
        masked.clear();
        masked.resize(samples.len(), Rgba([0, 0, 0, 0]));
      }
      let drawn_on = if has_mask { &mut masked } else { &mut pixels };
      for layer in run {
        let prepared = layer.layer.prepare(&frame, radius);
        for (pixel, at) in drawn_on.iter_mut().zip(&samples) {
          *pixel = prepared.composite(at, *pixel);
        }
      }
      if has_mask {
        for (pixel, color) in pixels.iter_mut().zip(&masked) {
          *pixel = color.composite_over(*pixel);
        }
      }
    }
    RgbaImage::from_fn(width, height, |x, y| pixels[(y * width + x) as usize])
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use frontbox_core::prelude::Resources;
  use frontbox_gfx::scene::{
    Fill, FillNode, Layer, LayerFrame, LoadedScene, Prop, Value, no_regions,
  };

  use super::*;
  use crate::Scenes;

  const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
  const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);
  const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);

  /// A page 4 by 2: `right` on its right half, blue by default; red along the top of its left half; and under them, red
  /// everywhere from 1 second in
  const PAGE: &str = r#"Scene(
    version: 2,
    variables: {"right": Color(0, 0, 255, 255)},
    timing: (duration: 2.0, cycle: Forever),
    layers: [
      Display(display: "Dmd", z: 1, layer: (
        fill: (base: Solid(Variable("right"))),
        region: (transform: [Translate(Fixed(3.0, 1.0))], base: Rect(width: Fixed(2.0), height: Fixed(2.0))),
      )),
      Display(display: "Dmd", layer: (
        fill: (base: Solid(Keyframes(keys: [(at: 0.0, value: (0, 0, 0, 0)), (at: 0.99, value: (0, 0, 0, 0)), (at: 1.0, value: (255, 0, 0, 255))]))),
      )),
      Display(display: "Dmd", layer: (
        fill: (base: Solid(Fixed(255, 0, 0, 255))),
        region: (transform: [Translate(Fixed(1.0, 0.5))], base: Rect(width: Fixed(2.0), height: Fixed(1.0))),
      )),
    ],
  )"#;

  fn resources(scenes: &[(&str, &str)]) -> Resources {
    let mut resources = Resources::without_folder();
    for (name, source) in scenes {
      resources.add::<Scenes>(*name, source.to_string());
    }
    resources
  }

  fn page() -> Scene {
    Scene::open(&resources(&[("page.scene", PAGE)]), "page.scene").unwrap()
  }

  fn row(image: &RgbaImage) -> Vec<Rgba<u8>> {
    (0..image.width()).map(|x| *image.get_pixel(x, 0)).collect()
  }

  #[test]
  fn its_display_layers_are_drawn_in_order_of_z() {
    let image = page().draw(4, 2, 0.0, 0, &Variables::new(), None);
    assert_eq!(row(&image), [RED, RED, BLUE, BLUE]);
  }

  #[test]
  fn it_plays_at_the_time_its_given() {
    let at = |time: f32| {
      *page()
        .draw(4, 2, time, 0, &Variables::new(), None)
        .get_pixel(0, 1)
    };
    assert_eq!(at(0.5), CLEAR);
    assert_eq!(at(1.5), RED);
  }

  #[test]
  fn its_variables_are_the_ones_its_given() {
    let variables = Variables::from([("right".into(), Value::from(RED))]);
    let image = page().draw(4, 2, 0.0, 0, &variables, None);
    assert_eq!(row(&image), [RED; 4]);
  }

  /// The color at `x` across the middle of a layer 4 by 2 at `time`, its fill drawing the page
  fn drawn(fill: FillNode, time: f32, variables: &Variables) -> Rgba<u8> {
    let page = page();
    let mut assets = frontbox_gfx::scene::Assets::new();
    assets.insert_scene("page.scene", LoadedScene::new(Arc::new(page)));
    let layer = Layer::new(Fill::new(fill));
    let timing = Some(frontbox_gfx::scene::Timing::new(
      10.0,
      frontbox_gfx::animation::Cycle::Forever,
    ));
    let frame = LayerFrame {
      time,
      timing,
      playback_seed: 0,
      variables,
      defaults: frontbox_gfx::scene::no_variables(),
      values: frontbox_gfx::scene::no_values(),
      modulators: frontbox_gfx::scene::no_modulators(),
      regions: no_regions(),
      assets: &assets,
      size: Vec2::new(4.0, 2.0),
      surface: Surface::Area,
      visits: None,
      music: None,
    };
    layer.sample(&Sample::new(Vec2::new(0.5, 1.5), 0.0), &frame)
  }

  fn scene_fill(start: Option<Prop<f32>>, variables: &[(&str, &str)]) -> FillNode {
    FillNode::Scene {
      name: "page.scene".into(),
      width: 4,
      height: 2,
      start,
      variables: variables
        .iter()
        .map(|(inner, outer)| (inner.to_string(), outer.to_string()))
        .collect(),
      size: Default::default(),
    }
  }

  #[test]
  fn a_scene_fill_plays_it_from_its_start_along_with_the_scene_its_in() {
    let fill = || scene_fill(None, &[]);
    // the bottom left is clear until the page is a second in
    assert_eq!(drawn(fill(), 0.5, &Variables::new()), CLEAR);
    assert_eq!(drawn(fill(), 1.5, &Variables::new()), RED);
    let started = scene_fill(Some(Prop::Fixed(1.0)), &[]);
    assert_eq!(drawn(started, 0.5, &Variables::new()), RED);
  }

  #[test]
  fn a_scene_fill_passes_on_the_variables_it_names() {
    let fill = scene_fill(None, &[("right", "page_right")]);
    let variables = Variables::from([("page_right".into(), Value::from(RED))]);
    let sample = |fill: FillNode, variables: &Variables| {
      let page = page();
      let mut assets = frontbox_gfx::scene::Assets::new();
      assets.insert_scene("page.scene", LoadedScene::new(Arc::new(page)));
      let frame = LayerFrame {
        time: 0.0,
        timing: Some(frontbox_gfx::scene::Timing::new(
          10.0,
          frontbox_gfx::animation::Cycle::Forever,
        )),
        playback_seed: 0,
        variables,
        defaults: frontbox_gfx::scene::no_variables(),
        values: frontbox_gfx::scene::no_values(),
        modulators: frontbox_gfx::scene::no_modulators(),
        regions: no_regions(),
        assets: &assets,
        size: Vec2::new(4.0, 2.0),
        surface: Surface::Area,
        visits: None,
        music: None,
      };
      Layer::new(Fill::new(fill)).sample(&Sample::new(Vec2::new(3.5, 0.5), 0.0), &frame)
    };
    assert_eq!(sample(fill.clone(), &variables), RED);
    assert_eq!(sample(fill, &Variables::new()), BLUE);
  }

  #[test]
  fn opening_a_scene_opens_the_scenes_it_draws() {
    let outer = r#"Scene(version: 2, timing: (duration: 1.0), layers: [
      Display(display: "Dmd", layer: (fill: (base: Scene(name: "page.scene", width: 4, height: 2)))),
    ])"#;
    let resources = resources(&[("page.scene", PAGE), ("outer.scene", outer)]);
    let scene = Scene::open(&resources, "outer.scene").unwrap();
    assert!(scene.assets.scene("page.scene").is_some());
  }

  #[test]
  fn a_scene_that_draws_itself_is_an_error() {
    let looped = |inner: &str| {
      format!(
        r#"Scene(version: 2, timing: (duration: 1.0), layers: [
          Display(display: "Dmd", layer: (fill: (base: Scene(name: "{inner}", width: 4, height: 2)))),
        ])"#
      )
    };
    let (a, b) = (looped("b.scene"), looped("a.scene"));
    let resources = resources(&[("a.scene", &a), ("b.scene", &b)]);
    let error = Scene::open(&resources, "a.scene").unwrap_err().to_string();
    assert!(error.contains("draws itself"), "{error}");
  }
}
