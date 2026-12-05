use glam::{Affine2, Vec2};
use image::Rgba;
use serde::{Deserialize, Serialize};

use crate::color::RgbaColor;
use crate::layout::Grid;
use crate::scene::{
  Bounds, Cover, Env, Fill, Graph, GraphMask, Inputs, LayerFrame, PreparedFill, PreparedShape,
  Prop, Sample, SceneError, Shape, ShapePose, Speed, Surface, Timing, Transform, Visits,
};

/// A fill drawn in a region, or a mask over the layers below it
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layer {
  /// Display name for editors and error messages. Doesn't need to be unique.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[cfg_attr(feature = "ts", ts(optional))]
  pub name: Option<String>,
  /// Skipped when drawing, but still validated by `check`. For the editor, to see the layers under it; `visible` is
  /// for the scene.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
  pub hidden: bool,
  /// Whether it's drawn, such as a score for a player who's in the game. Like any prop, it can come from a variable, or
  /// switch on keyframes; a number, as from a random prop or a wave, is visible from 0.5 up. Always visible if left out.
  #[serde(default = "always_visible", skip_serializing_if = "is_always_visible")]
  #[cfg_attr(feature = "ts", ts(as = "Option<Prop<bool>>", optional))]
  pub visible: Prop<bool>,
  pub fill: Fill,
  /// Where the layer draws, and what its fill is stretched over. `None` covers the whole viewport.
  #[serde(default, alias = "shape", skip_serializing_if = "Option::is_none")]
  #[cfg_attr(feature = "ts", ts(optional))]
  pub region: Option<Shape>,
  /// Draws nothing, and instead limits where the layers below it show: their alpha is multiplied by this layer's (its
  /// fill's alpha, where its region covers). The scene decides which layers are below it.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
  pub mask: bool,
  /// For a mask, shows the layers below outside it rather than inside it
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
  pub invert: bool,
  /// Limits the layer to a graph's nodes, with traversals over it. `None` draws at every sample.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[cfg_attr(feature = "ts", ts(optional))]
  pub graph: Option<GraphMask>,
}

impl Layer {
  pub fn new(fill: Fill) -> Self {
    Self {
      name: None,
      hidden: false,
      visible: always_visible(),
      fill,
      region: None,
      mask: false,
      invert: false,
      graph: None,
    }
  }

  pub fn name(mut self, name: impl Into<String>) -> Self {
    self.name = Some(name.into());
    self
  }

  pub fn hidden(mut self) -> Self {
    self.hidden = true;
    self
  }

  pub fn visible(mut self, visible: impl Into<Prop<bool>>) -> Self {
    self.visible = visible.into();
    self
  }

  pub fn region(mut self, region: Shape) -> Self {
    self.region = Some(region);
    self
  }

  /// Makes it a mask over the layers below it
  pub fn mask(mut self) -> Self {
    self.mask = true;
    self
  }

  /// Makes it a mask that shows the layers below outside it
  pub fn inverted_mask(mut self) -> Self {
    self.mask = true;
    self.invert = true;
    self
  }

  pub fn graph(mut self, graph: GraphMask) -> Self {
    self.graph = Some(graph);
    self
  }

  /// How logs and errors refer to the layer at `index`: its name, or else its 1-based position from the bottom (as the
  /// console numbers them)
  pub fn label(&self, index: usize) -> String {
    match &self.name {
      Some(name) => format!("layer \"{name}\""),
      None => format!("layer {}", index + 1),
    }
  }

  pub(crate) fn is_animated(&self) -> bool {
    self.fill.is_animated()
      || self.visible.is_animated()
      || self.region.as_ref().is_some_and(Shape::is_animated)
      || self.graph.as_ref().is_some_and(GraphMask::is_animated)
  }

  /// Adds the variables it reads to `inputs`
  pub fn read_inputs(&self, inputs: &mut Inputs) {
    self.visible.read_inputs(inputs);
    self.fill.read_inputs(inputs);
    self
      .region
      .iter()
      .for_each(|region| region.read_inputs(inputs));
    self
      .graph
      .iter()
      .for_each(|graph| graph.read_inputs(inputs));
  }

  /// Every fill the layer draws with: its own, then each of its region's strokes'
  pub fn fills(&self) -> impl Iterator<Item = &Fill> {
    let strokes = self.region.iter().flat_map(Shape::stroke_fills);
    std::iter::once(&self.fill).chain(strokes)
  }

  /// Names of the images the layer uses
  pub fn image_names(&self) -> impl Iterator<Item = &str> {
    self.fills().filter_map(|fill| fill.base.image_name())
  }

  /// Names of the scenes the layer draws inside it
  pub fn scene_names(&self) -> impl Iterator<Item = &str> {
    self.fills().filter_map(|fill| fill.base.scene_name())
  }

  /// Names of the fonts the layer's region uses
  pub fn font_names(&self) -> impl Iterator<Item = &str> {
    self
      .region
      .iter()
      .filter_map(|shape| shape.base.font_name())
  }

  /// Names of the shape generators that make its region's outline
  pub fn generator_names(&self) -> impl Iterator<Item = &str> {
    self
      .region
      .iter()
      .filter_map(|shape| shape.base.generator_name())
  }

  /// Validates what the types can't enforce, for the layer at `index` in a scene with `timing`
  pub fn check(&self, index: usize, timing: Option<Timing>) -> Result<(), SceneError> {
    if timing.is_none() && self.is_animated() {
      return Err(SceneError::NoTiming {
        layer: self.label(index),
      });
    }
    let traversals = self.graph.as_ref().map_or(&[][..], |mask| &mask.traversals);
    for (i, traversal) in traversals.iter().enumerate() {
      if traversals[..i]
        .iter()
        .any(|other| other.name == traversal.name)
      {
        return Err(SceneError::SameTraversalName {
          layer: self.label(index),
          traversal: traversal.name.clone(),
        });
      }
      if let Speed::Rate(Prop::Fixed(amount)) | Speed::Duration(Some(amount)) = traversal.speed
        && !(amount.is_finite() && amount > 0.0)
      {
        return Err(SceneError::NoSpeed {
          layer: self.label(index),
          traversal: traversal.name.clone(),
        });
      }
    }
    Ok(())
  }

  /// The color at a sample. A hidden layer, or one that isn't visible, draws nothing. Without a shape it's clipped to the
  /// viewport; a shape can extend past it. A mask's color is what it masks by, in its alpha; to draw any layer, mask or
  /// not, use [`PreparedLayer::composite`].
  ///
  /// To sample many points in one frame, [`Self::prepare`] once and sample that.
  pub fn sample(&self, at: &Sample, frame: &LayerFrame) -> Rgba<u8> {
    self.prepare(frame, at.radius).sample(at)
  }

  /// The layer resolved for `frame`, for samples of `radius`. Its props are resolved here rather than at each sample,
  /// except for a layer with a graph, whose visits differ from node to node.
  pub fn prepare<'a>(&'a self, frame: &LayerFrame<'a>, radius: f32) -> PreparedLayer<'a> {
    let by_node = self.graph.is_some() && frame.visits.is_some();
    let env = Env {
      lap: lap(frame.surface, radius),
      ..env(frame)
    };
    let shown = !self.hidden && self.visible.resolve(&env);
    let drawn = (shown && !by_node).then(|| Drawn::new(self, radius, &env));
    PreparedLayer {
      layer: self,
      frame: *frame,
      radius,
      shown,
      drawn,
    }
  }

  /// Draws the layer over `pixels`, a row at a time from the top left of `grid`
  pub fn sample_grid(&self, grid: &Grid, frame: &LayerFrame, pixels: &mut [Rgba<u8>]) {
    debug_assert_eq!(pixels.len(), grid.width * grid.height);
    let mut samples = grid.samples().peekable();
    let Some(first) = samples.peek() else {
      return;
    };
    let layer = self.prepare(frame, first.radius);
    for (pixel, at) in pixels.iter_mut().zip(samples) {
      *pixel = layer.composite(&at, *pixel);
    }
  }

  /// The traversals of the layer's graph for the current cycle, to pass in [`LayerFrame::visits`]. `graph` is built
  /// from the points the layer is sampled at.
  ///
  /// Traversals are planned a cycle at a time, so with fixed starts and rates this only changes from one cycle (or
  /// playback seed) to the next, and can be kept for the rest of the cycle.
  pub fn visits(&self, graph: &Graph, frame: &LayerFrame) -> Visits {
    let env = env(frame);
    let traversals = self.graph.as_ref().map_or(&[][..], |mask| &mask.traversals);
    Visits {
      traversals: traversals
        .iter()
        .map(|traversal| traversal.visits(graph, &env))
        .collect(),
    }
  }

  /// The area the layer draws in, as closed polygons in scene units for editor overlays: one for each copy of its shape.
  /// With no shape, that's the viewport. A collapsed shape has none.
  pub fn outline(&self, frame: &LayerFrame) -> Vec<Vec<Vec2>> {
    let env = env(frame);
    fill_outline(self.region.as_ref(), env.viewport, &env)
  }

  /// The [`ShapePose`] of the layer's shape, for editor handles. `None` with no shape, or a collapsed one.
  pub fn shape_pose(&self, frame: &LayerFrame) -> Option<ShapePose> {
    self.region.as_ref()?.pose(&env(frame))
  }
}

/// A [`Layer`] resolved for one frame, from [`Layer::prepare`]
pub struct PreparedLayer<'a> {
  layer: &'a Layer,
  frame: LayerFrame<'a>,
  /// The sample radius it was prepared for
  radius: f32,
  /// Whether it's drawn this frame. A layer prepared again at each node checks again there, as a visit can show it.
  shown: bool,
  /// `None` for a layer that isn't shown, or one prepared again at each node
  drawn: Option<Drawn<'a>>,
}

impl PreparedLayer<'_> {
  /// The color at a sample, as [`Layer::sample`] gives it. A sample of a radius other than the one prepared for is
  /// drawn too, but slower.
  pub fn sample(&self, at: &Sample) -> Rgba<u8> {
    self.drawn_at(at).unwrap_or(Rgba([0, 0, 0, 0]))
  }

  /// `below` with the layer drawn over it: its color composited over, or for a mask, `below` faded by the mask. A layer
  /// that isn't drawn leaves `below` as it is, so a hidden mask masks nothing.
  pub fn composite(&self, at: &Sample, below: Rgba<u8>) -> Rgba<u8> {
    match self.drawn_at(at) {
      None => below,
      Some(color) if self.layer.mask => {
        let opacity = color[3] as f32 / 255.0;
        let amount = if self.layer.invert {
          1.0 - opacity
        } else {
          opacity
        };
        let mut below = below;
        below[3] = (below[3] as f32 * amount).round() as u8;
        below
      }
      Some(color) => color.composite_over(below),
    }
  }

  /// The color at a sample, or `None` where the layer isn't drawn at all
  fn drawn_at(&self, at: &Sample) -> Option<Rgba<u8>> {
    if self.layer.hidden {
      return None;
    }
    if self.layer.graph.is_some() && at.node.is_none() {
      return Some(Rgba([0, 0, 0, 0]));
    }
    let by_node = self.layer.graph.is_some() && self.frame.visits.is_some();
    if !by_node && !self.shown {
      return None;
    }
    match &self.drawn {
      Some(drawn) if at.radius == self.radius => Some(drawn.sample(at)),
      _ => {
        let visits = self
          .frame
          .visits
          .zip(at.node)
          .map(|(visits, node)| visits.at(node));
        let env = Env {
          lap: lap(self.frame.surface, at.radius),
          visits,
          ..env(&self.frame)
        };
        if by_node && !self.layer.visible.resolve(&env) {
          return None;
        }
        Some(Drawn::new(self.layer, at.radius, &env).sample(at))
      }
    }
  }
}

/// What a layer draws, resolved for samples of one radius
struct Drawn<'a> {
  /// `None` if the region is collapsed
  fill: Option<PreparedArea<'a>>,
}

impl<'a> Drawn<'a> {
  fn new(layer: &'a Layer, radius: f32, env: &Env<'a>) -> Self {
    Self {
      fill: prepare_area(
        &layer.fill,
        layer.region.as_ref(),
        env.viewport,
        radius,
        env,
      ),
    }
  }

  fn sample(&self, at: &Sample) -> Rgba<u8> {
    self
      .fill
      .as_ref()
      .map_or(Rgba([0, 0, 0, 0]), |fill| fill.color(at))
  }
}

/// A fill clipped to its region, or to the viewport with none, resolved for samples of one radius
pub(crate) struct PreparedArea<'a> {
  clip: Clip,
  fill: PreparedFill<'a>,
  /// Each of the region's strokes' fills, in order. `None` where a transform collapses one, so it draws nothing.
  strokes: Vec<Option<PreparedFill<'a>>>,
}

impl PreparedArea<'_> {
  /// The fill's color at a sample, with edge coverage in alpha, a shape's shadows under it, and its strokes over it
  pub(crate) fn color(&self, at: &Sample) -> Rgba<u8> {
    match &self.clip {
      Clip::Viewport(viewport) if !viewport.contains(at.pos) => Rgba([0, 0, 0, 0]),
      Clip::Viewport(viewport) => self.fill.color(viewport.to_unit(at.pos)),
      Clip::Shape(shape) => match shape.cover(at) {
        Some(cover) => self.covered(shape, cover),
        None => Rgba([0, 0, 0, 0]),
      },
    }
  }

  /// The fill where a shape covers it, over the shape's shadows and under its strokes
  fn covered(&self, shape: &PreparedShape, cover: Cover) -> Rgba<u8> {
    let shadows = cover
      .shadows
      .into_iter()
      .fold(Rgba([0, 0, 0, 0]), |color, (amount, shadow)| {
        Rgba::over(covering(shadow, amount), color)
      });
    let at = shape.bounds.to_unit(cover.local);
    let color = if cover.amount > 0.0 {
      Rgba::over(covering(self.fill.color(at), cover.amount), shadows)
    } else {
      shadows
    };
    cover.strokes.into_iter().fold(color, |color, (amount, i)| {
      match self.strokes.get(i).and_then(Option::as_ref) {
        Some(stroke) => Rgba::over(covering(stroke.color(at), amount), color),
        None => color,
      }
    })
  }
}

/// What a fill is clipped to
enum Clip {
  Viewport(Bounds),
  Shape(PreparedShape),
}

/// `color` with its alpha scaled by how much of a sample it covers
fn covering(mut color: Rgba<u8>, coverage: f32) -> Rgba<u8> {
  color[3] = (color[3] as f32 * coverage).round() as u8;
  color
}

fn always_visible() -> Prop<bool> {
  Prop::Fixed(true)
}

fn is_always_visible(visible: &Prop<bool>) -> bool {
  matches!(visible, Prop::Fixed(true))
}

/// The resolve environment for a frame. With no sample radius to go on, `lap` assumes points dense enough that their
/// spacing doesn't matter.
pub(crate) fn env<'a>(frame: &LayerFrame<'a>) -> Env<'a> {
  Env {
    time: frame
      .timing
      .map_or(0.0, |timing| timing.local_time(frame.time)),
    cycle: frame
      .timing
      .map_or(0, |timing| timing.cycle_index(frame.time)),
    timing: frame.timing,
    playback_seed: frame.playback_seed,
    variables: frame.variables,
    defaults: frame.defaults,
    values: frame.values,
    modulators: frame.modulators,
    regions: frame.regions,
    depth: 0,
    assets: frame.assets,
    viewport: frame.surface.viewport(frame.size),
    lap: lap(frame.surface, 0.0),
    visits: None,
    fill_frame: Affine2::IDENTITY,
    music: frame.music,
  }
}

/// Lap length of a `Sequence` for `Rotate`: the line plus one point's width to close the loop, so the last point doesn't
/// land on the first when the ends wrap.
pub(crate) fn lap(surface: Surface, radius: f32) -> Option<f32> {
  (surface == Surface::Sequence).then_some(1.0 + 2.0 * radius)
}

/// The fill clipped to the region (or the viewport, with none), for samples of `radius`. `None` if either is collapsed,
/// so it draws nothing.
pub(crate) fn prepare_area<'a>(
  fill: &'a Fill,
  region: Option<&'a Shape>,
  viewport: Bounds,
  radius: f32,
  env: &Env<'a>,
) -> Option<PreparedArea<'a>> {
  let (clip, footprint, size) = match region {
    None => (
      Clip::Viewport(viewport),
      viewport.to_unit_length(radius),
      viewport.size(),
    ),
    Some(shape) => {
      let shape = shape.prepare(env)?;
      let footprint =
        shape.to_local.matrix2.abs() * Vec2::splat(radius) * shape.bounds.to_unit_length(1.0);
      let size = shape.bounds.size();
      (Clip::Shape(shape), footprint, size)
    }
  };
  let prepare = |fill: &'a Fill| {
    let env = &Env {
      fill_frame: fill_frame(fill, &clip),
      ..*env
    };
    fill.prepare(footprint, size, env)
  };
  let strokes = region
    .into_iter()
    .flat_map(Shape::stroke_fills)
    .map(prepare)
    .collect();
  Some(PreparedArea {
    fill: prepare(fill)?,
    strokes,
    clip,
  })
}

/// Scene units to the unit box the fill is stretched over, for `Transform::Fit`. Identity for a fill that doesn't use it.
fn fill_frame(fill: &Fill, clip: &Clip) -> Affine2 {
  if !fill
    .transform
    .iter()
    .any(|transform| matches!(transform, Transform::Fit(_)))
  {
    return Affine2::IDENTITY;
  }
  match clip {
    Clip::Viewport(viewport) => viewport.to_unit_affine(),
    Clip::Shape(shape) => shape.bounds.to_unit_affine() * shape.to_local,
  }
}

/// The area a fill is drawn in, as closed polygons in scene units
pub(crate) fn fill_outline(shape: Option<&Shape>, viewport: Bounds, env: &Env) -> Vec<Vec<Vec2>> {
  match shape {
    None => {
      let Bounds { min, max } = viewport;
      vec![vec![
        min,
        Vec2::new(max.x, min.y),
        max,
        Vec2::new(min.x, max.y),
      ]]
    }
    Some(shape) => shape.outline(env),
  }
}
