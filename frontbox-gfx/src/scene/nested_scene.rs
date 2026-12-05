use std::fmt;
use std::sync::{Arc, Mutex};

use image::RgbaImage;

use crate::scene::{MusicTime, Picture, Variables};

/// A scene that another draws inside it, through a [`FillNode::Scene`](crate::scene::FillNode::Scene). Scenes are
/// `frontbox-scene`'s, which this crate doesn't know, so that crate draws them through this.
pub trait NestedScene: fmt::Debug + Send + Sync {
  /// Its display layers drawn on an image `width` by `height`, `time` seconds after it started, with `variables` from
  /// the scene it's in and `playback_seed` for its random props. `music` is where the music being heard is, which
  /// the scene it's in keeps time with.
  fn draw(
    &self,
    width: u32,
    height: u32,
    time: f32,
    playback_seed: u32,
    variables: &Variables,
    music: Option<&MusicTime>,
  ) -> RgbaImage;
}

/// A [`NestedScene`] in a scene's [`Assets`](crate::scene::Assets), which keeps its latest images so that every sample
/// of a frame, and every layer drawing it the same way, shares one drawing. Clones share what's kept.
#[derive(Debug, Clone)]
pub struct LoadedScene {
  scene: Arc<dyn NestedScene>,
  kept: Arc<Mutex<Vec<(DrawnKey, Arc<Picture>)>>>,
}

impl LoadedScene {
  /// Drawings kept: enough for a frame with a few layers drawing the same scene at different times or sizes
  const KEPT: usize = 4;

  pub fn new(scene: Arc<dyn NestedScene>) -> Self {
    Self {
      scene,
      kept: Arc::default(),
    }
  }

  /// The scene drawn as [`NestedScene::draw`] says, unless it's kept from being drawn that way before
  pub(crate) fn draw(
    &self,
    width: u32,
    height: u32,
    time: f32,
    playback_seed: u32,
    variables: Variables,
    music: Option<&MusicTime>,
  ) -> Arc<Picture> {
    let key = DrawnKey {
      width,
      height,
      time: time.to_bits(),
      playback_seed,
      variables,
      music: music.cloned(),
    };
    if let Some((_, picture)) = self
      .kept
      .lock()
      .unwrap()
      .iter()
      .find(|(kept, _)| *kept == key)
    {
      return picture.clone();
    }
    let image = self
      .scene
      .draw(width, height, time, playback_seed, &key.variables, key.music.as_ref());
    let picture = Arc::new(Picture::new(image));
    let mut kept = self.kept.lock().unwrap();
    if kept.len() >= Self::KEPT {
      kept.remove(0);
    }
    kept.push((key, picture.clone()));
    picture
  }
}

/// What a scene was drawn with
#[derive(Debug, PartialEq)]
struct DrawnKey {
  width: u32,
  height: u32,
  /// As bits, so keys can be compared exactly
  time: u32,
  playback_seed: u32,
  variables: Variables,
  music: Option<MusicTime>,
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::sync::atomic::{AtomicUsize, Ordering};

  use glam::Vec2;
  use image::Rgba;

  use super::*;
  use crate::animation::Cycle;
  use crate::scene::value::tests::env;
  use crate::scene::{
    Assets, Env, Fill, FillNode, ImageSize, NamedValue, Prop, Timing, Value, Values, file,
  };

  const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
  const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);

  /// A scene drawn as columns, red for as many whole seconds as it's been playing and blue for the rest, or red for
  /// its `reds` variable's number of them when that's set. It has a named value of its own, `two`.
  #[derive(Debug, Default)]
  struct Columns {
    draws: AtomicUsize,
  }

  impl NestedScene for Columns {
    fn draw(
      &self,
      width: u32,
      height: u32,
      time: f32,
      _: u32,
      variables: &Variables,
      _: Option<&MusicTime>,
    ) -> RgbaImage {
      self.draws.fetch_add(1, Ordering::Relaxed);
      let reds = match variables.get("reds") {
        Some(Value::Float(reds)) => *reds,
        Some(Value::Named(name)) if name == "two" => 2.0,
        _ => time.floor(),
      };
      RgbaImage::from_fn(
        width,
        height,
        |x, _| {
          if (x as f32) < reds { RED } else { BLUE }
        },
      )
    }
  }

  fn scene_fill(start: Option<Prop<f32>>, variables: &[(&str, &str)], size: ImageSize) -> Fill {
    Fill::new(FillNode::Scene {
      name: "columns.scene".into(),
      width: 4,
      height: 2,
      start,
      variables: variables
        .iter()
        .map(|(inner, outer)| (inner.to_string(), outer.to_string()))
        .collect::<BTreeMap<_, _>>(),
      size,
    })
  }

  /// The colors across the middle of the fill's unit box, 4 by 2 in scene units, `time` into a scene that loops every
  /// 10 seconds
  fn row(fill: &Fill, time: f32, variables: &Variables, values: &Values) -> Vec<Rgba<u8>> {
    let mut assets = Assets::new();
    assets.insert_scene(
      "columns.scene",
      LoadedScene::new(Arc::new(Columns::default())),
    );
    let timing = Timing::new(10.0, Cycle::Forever);
    let env = Env {
      assets: &assets,
      values,
      timing: Some(timing),
      cycle: timing.cycle_index(time),
      ..env(timing.local_time(time), variables)
    };
    let prepared = fill.prepare(Vec2::ZERO, Vec2::new(4.0, 2.0), &env).unwrap();
    [-0.375, -0.125, 0.125, 0.375]
      .into_iter()
      .map(|x| prepared.color(Vec2::new(x, 0.0)))
      .collect()
  }

  #[test]
  fn it_plays_from_its_start_along_with_the_scene_its_in() {
    let fill = scene_fill(None, &[], ImageSize::Stretch);
    let none = Variables::new();
    assert_eq!(row(&fill, 0.0, &none, &Values::new()), [BLUE; 4]);
    assert_eq!(
      row(&fill, 2.5, &none, &Values::new()),
      [RED, RED, BLUE, BLUE]
    );
    // and on, past the end of the scene's first cycle
    assert_eq!(row(&fill, 13.0, &none, &Values::new()), [RED; 4]);
    let started = scene_fill(Some(Prop::Fixed(1.0)), &[], ImageSize::Stretch);
    assert_eq!(
      row(&started, 2.5, &none, &Values::new()),
      [RED, RED, RED, BLUE]
    );
  }

  #[test]
  fn it_gets_the_variables_it_names_as_this_scene_has_them() {
    let fill = scene_fill(None, &[("reds", "page_reds")], ImageSize::Stretch);
    let given = Variables::from([("page_reds".into(), Value::Float(1.0))]);
    assert_eq!(
      row(&fill, 0.0, &given, &Values::new()),
      [RED, BLUE, BLUE, BLUE]
    );
    // pointing at a named value, it gets that value
    let named = Variables::from([("page_reds".into(), Value::named("three"))]);
    let values = Values::from([("three".into(), NamedValue::Float(Prop::Fixed(3.0)))]);
    assert_eq!(row(&fill, 0.0, &named, &values), [RED, RED, RED, BLUE]);
    // pointing at one this scene doesn't have, it gets the name, to look up among its own
    let its_own = Variables::from([("page_reds".into(), Value::named("two"))]);
    assert_eq!(
      row(&fill, 0.0, &its_own, &Values::new()),
      [RED, RED, BLUE, BLUE]
    );
  }

  #[test]
  fn a_drawing_is_kept_for_the_same_moment_and_variables() {
    let columns = Arc::new(Columns::default());
    let loaded = LoadedScene::new(columns.clone());
    loaded.draw(4, 2, 1.0, 0, Variables::new(), None);
    loaded.draw(4, 2, 1.0, 0, Variables::new(), None);
    assert_eq!(columns.draws.load(Ordering::Relaxed), 1);
    loaded.draw(4, 2, 2.0, 0, Variables::new(), None);
    loaded.draw(
      4,
      2,
      1.0,
      0,
      Variables::from([("reds".into(), Value::Float(1.0))]),
      None,
    );
    assert_eq!(columns.draws.load(Ordering::Relaxed), 3);
  }

  #[test]
  fn it_round_trips_through_ron_with_nothing_left_at_its_default_written() {
    for (fill, written_with) in [
      (
        scene_fill(None, &[], ImageSize::Stretch),
        [false, false, false],
      ),
      (
        scene_fill(
          Some(Prop::Fixed(1.0)),
          &[("reds", "page_reds")],
          ImageSize::Native,
        ),
        [true, true, true],
      ),
    ] {
      let written = file::save(&fill).unwrap();
      let read: Fill = file::load(&written).unwrap();
      assert_eq!(
        [
          written.contains("start"),
          written.contains("variables"),
          written.contains("size")
        ],
        written_with,
        "{written}"
      );
      let given = Variables::from([("page_reds".into(), Value::Float(2.0))]);
      assert_eq!(
        row(&read, 2.0, &given, &Values::new()),
        row(&fill, 2.0, &given, &Values::new()),
        "{written}"
      );
    }
  }
}
