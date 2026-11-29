use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Affine2, Mat2, Vec2};
use image::Rgba;
use serde::{Deserialize, Serialize};

use crate::scene::layer::{env, lap};
use crate::scene::{
  Bounds, Contour, Cut, Env, Fill, Generated, Inputs, LayerFrame, Node, PreparedAdjust,
  PreparedShadow, PreparedStroke, Prop, Reshape, Sample, ShapeAdjust, ShiftLine, TextAlign,
  TextOutline, TextOverflow, TextSource, Transform, VerticalAlign, layout_text,
};

/// Points in the outline polygon of a round shape
const ROUND_OUTLINE_POINTS: usize = 64;

/// Cap on a star's legs, well past where they can be told apart
const MAX_LEGS: f32 = 360.0;

/// Cap on the copies a shape's `Mirror`s and `Revolve`s make between them
const MAX_COPIES: usize = 1024;

/// Line segments per bezier span when flattening it to a polyline
const BEZIER_STEPS: usize = 24;

/// Cap on a spiral's turns, well past where they can be told apart
const MAX_TURNS: f32 = 64.0;

/// Cap on a wave's runs, well past where they can be told apart
const MAX_RUNS: f32 = 256.0;

/// Line segments per run of a smooth wave
const WAVE_STEPS: usize = 16;

/// The area a layer is drawn in
pub type Shape = Node<ShapeNode, ShapeAdjust>;

/// Base shapes, defined around the origin in local space. Transforms place them in the scene.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ShapeNode {
  Circle {
    radius: Prop<f32>,
  },
  Ellipse {
    #[serde(alias = "r2")]
    rx: Prop<f32>,
    #[serde(alias = "r1")]
    ry: Prop<f32>,
  },
  Rect {
    width: Prop<f32>,
    height: Prop<f32>,
  },
  /// Four corners: one at the top and one at the bottom, `height` apart, and one either side, `width` apart, halfway
  /// down. A `Shift` moves the side corners up or down.
  Diamond {
    width: Prop<f32>,
    height: Prop<f32>,
  },
  /// `legs` triangles out from the origin to `radius`, spaced evenly around it, each `leg_width` times `radius` across
  /// where its base crosses the origin, so the legs keep their shape as the radius changes. The first points up and
  /// they go clockwise, so one leg is a triangle with its base on the origin. `legs` is truncated to a whole number.
  Star {
    radius: Prop<f32>,
    legs: Prop<f32>,
    leg_width: Prop<f32>,
  },
  /// A band pointing up, as an arrow insert is: a box `width` by `height` whose top rises to a point in the middle,
  /// with straight sides below it and its bottom cut in to match, so it's as thick in the middle as at its sides. The
  /// point rises `notch` (0 to 1) of the height, and the cut reaches as far up: 0 is a rect, and by 1 it has thinned
  /// to nothing.
  Chevron {
    width: Prop<f32>,
    height: Prop<f32>,
    notch: Prop<f32>,
  },
  /// A closed polygon
  Polygon {
    #[cfg_attr(feature = "ts", ts(as = "Vec<Prop<[f32; 2]>>"))]
    points: Vec<Prop<Vec2>>,
  },
  /// A line through points, from the first to the last. It has no inside, so a layer's fill covers none of it: a
  /// [`Stroke`] draws it, centered on it whatever its `align`, with round ends and corners. A [`Sweep`] can follow it.
  ///
  /// [`Stroke`]: crate::scene::ShapeAdjust::Stroke
  /// [`Sweep`]: crate::scene::Sweep
  #[serde(alias = "Route")]
  Polyline {
    #[cfg_attr(feature = "ts", ts(as = "Vec<Prop<[f32; 2]>>"))]
    points: Vec<Prop<Vec2>>,
  },
  /// A smooth line through points. Like a [`ShapeNode::Polyline`], it has no inside, and a stroke draws it.
  Bezier {
    points: Vec<BezierPoint>,
  },
  /// A line winding out clockwise from the origin, `turns` times around, to end `radius` out from it pointing up. With
  /// a `flare` of 0 its turns are evenly spaced, and with more each is `1 + flare` times as far from the one inside it
  /// as that is from the one inside it, so they crowd in toward the middle as a logarithmic spiral's do. Like a
  /// [`ShapeNode::Polyline`], it has no inside, and a stroke draws it.
  Spiral {
    radius: Prop<f32>,
    turns: Prop<f32>,
    flare: Prop<f32>,
  },
  /// A line across a box `width` by `height`, left to right, crossing from its bottom to its top and back `runs` times
  /// in the way its `style` says. `runs` is truncated to a whole number. Like a
  /// [`ShapeNode::Polyline`], it has no inside, and a stroke draws it.
  Wave {
    width: Prop<f32>,
    height: Prop<f32>,
    runs: Prop<f32>,
    #[serde(default)]
    style: WaveStyle,
  },
  /// `text` in the font named `font`, in a box `width` by `height` around the origin. `size` is the font's em. Lines
  /// break at line breaks, and between words where the next would run past the box, or are cut short with an ellipsis
  /// there, as `overflow` says. `align` places each line across
  /// the box and `vertical_align` places them all up and down it, and what runs past the box is cut off. `kerning` is
  /// room added between characters and `leading` room added between lines, both in scene units and 0 by default. The
  /// box is what a fill is stretched over. With no font by that name, it draws nothing.
  Text {
    text: TextSource,
    font: String,
    size: Prop<f32>,
    width: Prop<f32>,
    height: Prop<f32>,
    #[serde(default)]
    align: TextAlign,
    #[serde(default)]
    vertical_align: VerticalAlign,
    #[serde(default = "no_spacing")]
    kerning: Prop<f32>,
    #[serde(default = "no_spacing")]
    leading: Prop<f32>,
    #[serde(default, skip_serializing_if = "TextOverflow::is_wrap")]
    #[cfg_attr(feature = "ts", ts(as = "Option<TextOverflow>", optional))]
    overflow: TextOverflow,
  },
  /// The outline a [`ShapeGenerator`](crate::scene::ShapeGenerator) makes, in code outside the scene, by the name it
  /// has in the scene's [`Assets`](crate::scene::Assets). `settings` sets
  /// the generator's settings by name, and one left out is at its default. It's areas or lines as the generator makes
  /// them, each area covered as one with the others. Transforms that reshape an outline (`Shift`, `Bulge`, `Round`)
  /// leave it as it is. With no generator by that name, it draws nothing.
  External {
    generator: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(
      feature = "ts",
      ts(as = "Option<BTreeMap<String, Prop<f32>>>", optional)
    )]
    settings: BTreeMap<String, Prop<f32>>,
  },
}

/// How a [`ShapeNode::Wave`] crosses from one side of its box to the other
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveStyle {
  /// Easing off at each side, as a sine wave does
  #[default]
  Smooth,
  /// Straight from each side to the other, turning sharply at them
  Zigzag,
  /// Straight up or down, then straight along a side to the next run, snaking back and forth through the box in square
  /// turns. Its first run is up the box's left side and its last up or down its right, with the rest evenly spaced
  /// between, so it starts and ends on a run rather than partway along a side.
  Square,
}

/// A point a [`ShapeNode::Bezier`] passes through
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BezierPoint {
  #[cfg_attr(feature = "ts", ts(as = "Prop<[f32; 2]>"))]
  pub point: Prop<Vec2>,
  /// Tangent handle, relative to `point`. The curve leaves toward `point + handle` and arrives from `point - handle`, so
  /// it's always smooth through the point.
  #[cfg_attr(feature = "ts", ts(as = "Prop<[f32; 2]>"))]
  pub handle: Prop<Vec2>,
}

/// A snapshot of a shape at one moment, with what an editor needs to draw it and its handles
#[derive(Debug, Clone, PartialEq)]
pub struct ShapePose {
  /// The affine for each transform, in order
  pub transforms: Vec<Affine2>,
  /// Bounds in local space, before transforms
  pub bounds: Bounds,
  /// Local-space points of a polygon, polyline, or bezier, or where each of an external shape's generator's handles
  /// is. Empty for other shapes.
  pub points: Vec<Vec2>,
  /// Bezier handles, relative to their points. Empty for other shapes.
  pub handles: Vec<Vec2>,
  /// For each `Shift`, where it moves the shape. `None` for other transforms.
  pub shifts: Vec<Option<ShiftLine>>,
  /// Where the shape's center is going into each transform, in the space the ones before it put the shape in, then in
  /// scene space after the last. A `Rotate` turns around it.
  pub pivots: Vec<Vec2>,
  /// For each transform, the center of a `Mirror`, `Revolve`, or `Bisect`, in the space the ones before it put the shape
  /// in. `None` for other transforms.
  pub centers: Vec<Option<Vec2>>,
  /// For each `Scale`, the point it keeps still, in the space the transforms before it put the shape in. `None` for
  /// other transforms.
  pub anchors: Vec<Option<Vec2>>,
  /// For each `Mirror` or `Bisect`, the direction its line runs through its center, unit length. `None` for other
  /// transforms.
  pub lines: Vec<Option<Vec2>>,
  /// Outline of the shape itself in scene space, without what a `Mirror`, `Revolve`, or `Bisect` does to it. Closed,
  /// except for polylines and beziers.
  pub outline: Vec<Vec2>,
  /// For each transform, the pose of the layer region its `Sweep` follows, if any. The path's coordinates are translate
  /// values.
  pub paths: Vec<Option<ShapePose>>,
}

impl Shape {
  /// The shape as it is in `env`, to cover any number of samples with. `None` if it's collapsed.
  /// Where it covers in `frame`, for samples of `radius`, for something that's decided by whether a point is in a shape
  /// rather than drawn in it
  pub fn covering(&self, frame: &LayerFrame, radius: f32) -> Covering {
    let env = Env {
      lap: lap(frame.surface, radius),
      ..env(frame)
    };
    Covering {
      shape: self.prepare(&env),
    }
  }

  /// Its [`ShapePose`] in `frame`, for editor handles on a shape that isn't a layer's region. `None` for a collapsed
  /// one.
  pub fn pose_in(&self, frame: &LayerFrame) -> Option<ShapePose> {
    self.pose(&env(frame))
  }

  pub(crate) fn prepare(&self, env: &Env) -> Option<PreparedShape> {
    let bounds = self.base.bounds(env);
    let to_scene = self.to_scene(bounds.center(), env)?;
    let open = self.base.is_open(env);
    let edge = match self.reshaped(env) {
      Some((outline, _)) if open => Edge::Line(outline),
      Some((outline, _)) => Edge::Polygon(outline),
      None => self.base.edge(env, to_scene),
    };
    let (mut strokes, mut shadows, mut feather) = (Vec::new(), Vec::new(), 0.0);
    for adjust in &self.adjust {
      match adjust.prepare(env) {
        // a line has no inside for a stroke to be on, or outside to be off
        PreparedAdjust::Stroke(stroke) if open => strokes.push(stroke.centered()),
        PreparedAdjust::Stroke(stroke) => strokes.push(stroke),
        PreparedAdjust::Feather(width) => feather += width,
        PreparedAdjust::Shadow(shadow) => shadows.push(shadow),
      }
    }
    let edge_reach = strokes
      .iter()
      .map(PreparedStroke::reach)
      .fold(0.0, f32::max);
    // how far what's inside each of a tier's copies reaches, in the space it's placed from
    let mut extent = edge.extent();
    let tiers = self
      .tiers(bounds.center(), env)
      .into_iter()
      .map(|tier| {
        let tile = extent;
        // repeated along an axis, it has no end there
        let within = tier
          .spacing
          .map_or(tile, |spacing| tile.endless(spacing.cmpgt(Vec2::ZERO)));
        let copies: Vec<PreparedCopy> = tier
          .placed
          .into_iter()
          .map(|placed| PreparedCopy {
            to_local: placed.to_scene.inverse(),
            reach: within.placed(placed.to_scene),
            cuts: placed.cuts,
          })
          .collect();
        extent = copies
          .iter()
          .map(|copy| copy.reach)
          .reduce(|all, reach| all.around(reach))
          .unwrap_or(Bounds::EVERYWHERE);
        PreparedTier {
          repeat: tier.spacing.map(|spacing| Repeat { spacing, tile }),
          copies,
        }
      })
      .collect();
    Some(PreparedShape {
      edge,
      bounds,
      to_local: to_scene.inverse(),
      tiers,
      strokes,
      feather,
      edge_reach,
      shadows,
    })
  }

  /// Outline in scene space, as a closed loop for each copy of the shape, with what's cut from it left off. A polyline
  /// or bezier isn't cut, and its loops don't close. Empty if the shape is collapsed.
  pub(crate) fn outline(&self, env: &Env) -> Vec<Vec<Vec2>> {
    let bounds = self.base.bounds(env);
    if self.to_scene(bounds.center(), env).is_none() {
      return Vec::new();
    }
    let own = self.own_outlines(env);
    let open = self.base.is_open(env);
    let placed = self
      .placements(bounds.center(), env)
      .into_iter()
      .flat_map(|placed| {
        own
          .iter()
          .map(|part| {
            let outline: Vec<Vec2> = part
              .iter()
              .map(|p| placed.to_scene.transform_point2(*p))
              .collect();
            if open {
              outline
            } else {
              placed
                .cuts
                .iter()
                .fold(outline, |outline, cut| clipped(&outline, cut))
            }
          })
          .collect::<Vec<_>>()
      });
    placed.filter(|outline| !outline.is_empty()).collect()
  }

  /// `None` if a transform collapses the shape
  pub(crate) fn pose(&self, env: &Env) -> Option<ShapePose> {
    let bounds = self.base.bounds(env);
    let to_scene = self.to_scene(bounds.center(), env)?;
    let steps = self.steps(bounds.center(), env);
    let last = self.transform.last().zip(steps.last());
    let end = last.map_or(bounds.center(), |(transform, (affine, center))| {
      transform.center(*center, *affine, env)
    });
    let points = match &self.base {
      ShapeNode::Polygon { points } | ShapeNode::Polyline { points } => {
        points.iter().map(|p| p.resolve(env)).collect()
      }
      ShapeNode::Bezier { points } => points.iter().map(|p| p.point.resolve(env)).collect(),
      ShapeNode::External { .. } => self.base.generator_handles(env),
      _ => Vec::new(),
    };
    let handles = match &self.base {
      ShapeNode::Bezier { points } => points.iter().map(|p| p.handle.resolve(env)).collect(),
      _ => Vec::new(),
    };
    let (outline, shifts) = self
      .reshaped(env)
      .unwrap_or_else(|| (self.base.outline(env), vec![None; self.transform.len()]));
    Some(ShapePose {
      transforms: steps.iter().map(|(affine, _)| *affine).collect(),
      bounds,
      points,
      handles,
      pivots: steps
        .iter()
        .map(|(_, center)| *center)
        .chain([end])
        .collect(),
      centers: self
        .transform
        .iter()
        .map(|transform| transform.copy_center(env))
        .collect(),
      anchors: self
        .transform
        .iter()
        .zip(&steps)
        .map(|(transform, (_, center))| transform.anchor(*center, env))
        .collect(),
      lines: self
        .transform
        .iter()
        .map(|transform| transform.line(env))
        .collect(),
      shifts,
      outline: outline
        .into_iter()
        .map(|p| to_scene.transform_point2(p))
        .collect(),
      paths: self
        .transform
        .iter()
        .map(|transform| {
          transform
            .path(env)
            .and_then(|(path, path_env)| path.pose(&path_env))
        })
        .collect(),
    })
  }

  /// The base's outlines in local space, with each `Shift`, `Bulge`, and `Round` applied: one, or a generator's parts
  fn own_outlines(&self, env: &Env) -> Vec<Vec<Vec2>> {
    self
      .reshaped(env)
      .map_or_else(|| self.base.outlines(env), |(outline, _)| vec![outline])
  }

  /// The base's outline in local space with each `Shift`, `Bulge`, and `Round` applied, and for each transform, where a
  /// `Shift` moves the shape. `None` without any of them, or for text or a generator's outline, which aren't reshaped.
  fn reshaped(&self, env: &Env) -> Option<(Vec<Vec2>, Vec<Option<ShiftLine>>)> {
    if matches!(
      self.base,
      ShapeNode::Text { .. } | ShapeNode::External { .. }
    ) || self
      .transform
      .iter()
      .all(|transform| transform.reshape(env).is_none())
    {
      return None;
    }
    let mut contour = self.base.contour(env);
    // local space to the one each transform starts from
    let mut before = Affine2::IDENTITY;
    let mut lines = Vec::with_capacity(self.transform.len());
    for (transform, (affine, center)) in self
      .transform
      .iter()
      .zip(self.steps(self.base.bounds(env).center(), env))
    {
      if let Some(reshape) = transform
        .reshape(env)
        .filter(|_| before.matrix2.determinant().abs() > f32::EPSILON)
      {
        let placed = contour.transformed(before);
        lines.push(match reshape {
          Reshape::Shift(shift) => Some(shift.line(&placed.points(), center)),
          _ => None,
        });
        contour = reshape.apply(&placed, center).transformed(before.inverse());
      } else {
        lines.push(None);
      }
      before = affine * before;
    }
    Some((contour.points(), lines))
  }

  /// Each copy of the shape its `Mirror`s and `Revolve`s draw, the shape itself first, with what its `Bisect`s cut from
  /// it. A `Repeat`'s copies have no end, so they're left out. Assumes the shape isn't collapsed.
  fn placements(&self, center: Vec2, env: &Env) -> Vec<Placement> {
    let placed = self.tiers(center, env).into_iter().map(|tier| tier.placed);
    placed
      .reduce(|inside, outside| {
        outside
          .iter()
          .flat_map(|outer| inside.iter().map(|inner| inner.placed(outer)))
          .take(MAX_COPIES)
          .collect()
      })
      .unwrap_or_default()
  }

  /// The shape's copies, split into tiers at each `Repeat`, from the shape outward. The first tier's copies are of the
  /// shape itself, and each one after places copies of the tier before it, repeated. A `Rotate` on a `Sequence` adds a
  /// last tier that repeats everything along the line. Assumes the shape isn't collapsed.
  fn tiers(&self, center: Vec2, env: &Env) -> Vec<Tier> {
    let mut tiers = Vec::new();
    let mut placed = vec![Placement::unmoved()];
    let mut spacing = None;
    let mut close = |placed: &mut Vec<Placement>, spacing: &mut Option<Vec2>, next: Vec2| {
      tiers.push(Tier {
        placed: std::mem::replace(placed, vec![Placement::unmoved()]),
        spacing: spacing.replace(next),
      });
    };
    for (transform, affine) in self.transform.iter().zip(self.affines(center, env)) {
      if let Some(next) = transform.repeat(env) {
        close(&mut placed, &mut spacing, next);
        continue;
      }
      let moves = transform.copies(env).unwrap_or_else(|| vec![affine]);
      placed = placed
        .iter()
        .flat_map(|placement| moves.iter().map(|moved| placement.moved(*moved)))
        .take(MAX_COPIES)
        .collect();
      if let Some(cut) = transform.cut(env) {
        placed
          .iter_mut()
          .for_each(|placement| placement.cuts.push(cut));
      }
    }
    if let Some(lap) = self.lap(env) {
      close(&mut placed, &mut spacing, Vec2::new(lap, 0.0));
    }
    tiers.push(Tier { placed, spacing });
    tiers
  }

  /// The scene-space point `phase` (0 to 1) of the way along the outline. The origin if there's no outline.
  pub(crate) fn along(&self, phase: f32, env: &Env) -> Vec2 {
    let own = match self.reshaped(env) {
      Some((outline, _)) if self.base.is_open(env) => along_line(&outline, phase),
      Some((outline, _)) => along_loop(&outline, phase),
      None => self.base.along(phase, env),
    };
    match self.to_scene(self.base.bounds(env).center(), env) {
      Some(to_scene) => to_scene.transform_point2(own),
      None => Vec2::ZERO,
    }
  }

  /// Whether it changes over a scene's time
  pub fn is_animated(&self) -> bool {
    self.base.is_animated()
      || self.transform.iter().any(Transform::is_animated)
      || self.adjust.iter().any(ShapeAdjust::is_animated)
  }

  /// Adds the variables it reads to `inputs`
  pub fn read_inputs(&self, inputs: &mut Inputs) {
    self.base.read_inputs(inputs);
    self
      .transform
      .iter()
      .for_each(|transform| transform.read_inputs(inputs));
    self
      .adjust
      .iter()
      .for_each(|adjust| adjust.read_inputs(inputs));
  }

  /// The inputs of what decides where its outline is, which is everything but its adjusts: what a sweep along it reads
  pub(crate) fn read_path_inputs(&self, inputs: &mut Inputs) {
    self.base.read_inputs(inputs);
    self
      .transform
      .iter()
      .for_each(|transform| transform.read_inputs(inputs));
  }

  /// Each stroke's fill, in order
  pub(crate) fn stroke_fills(&self) -> impl Iterator<Item = &Fill> {
    self.adjust.iter().filter_map(|adjust| match adjust {
      ShapeAdjust::Stroke { fill, .. } => Some(fill),
      _ => None,
    })
  }
}

impl ShapeNode {
  pub fn circle(radius: f32) -> Self {
    Self::Circle {
      radius: radius.into(),
    }
  }

  /// Text centered in a box `frame` wide and tall
  pub fn text(
    text: impl Into<TextSource>,
    font: impl Into<String>,
    size: f32,
    frame: Vec2,
  ) -> Self {
    Self::Text {
      text: text.into(),
      font: font.into(),
      size: size.into(),
      width: frame.x.into(),
      height: frame.y.into(),
      align: TextAlign::default(),
      vertical_align: VerticalAlign::default(),
      kerning: no_spacing(),
      leading: no_spacing(),
      overflow: TextOverflow::default(),
    }
  }

  /// The name of the font it draws text in, if it's text
  pub fn font_name(&self) -> Option<&str> {
    match self {
      Self::Text { font, .. } => Some(font),
      _ => None,
    }
  }

  /// The name of the generator that makes its outline, if it's external
  pub fn generator_name(&self) -> Option<&str> {
    match self {
      Self::External { generator, .. } => Some(generator),
      _ => None,
    }
  }

  /// Each name it sets a generator setting by, if it's external
  pub fn generator_settings(&self) -> impl Iterator<Item = &str> {
    let settings = match self {
      Self::External { settings, .. } => Some(settings.keys().map(String::as_str)),
      _ => None,
    };
    settings.into_iter().flatten()
  }

  /// A generator's output at `env`. `None` for a shape that isn't external, or a generator the assets don't have.
  fn generated(&self, env: &Env) -> Option<Arc<Generated>> {
    let Self::External {
      generator,
      settings,
    } = self
    else {
      return None;
    };
    let loaded = env.assets.shape_generator(generator)?;
    Some(
      loaded.generate(env.time, env.cycle, env.playback_seed, |name| {
        settings.get(name).map(|setting| setting.resolve(env))
      }),
    )
  }

  /// Where each of its generator's handles is at `env`. None for a shape that isn't external, or a generator the
  /// assets don't have.
  fn generator_handles(&self, env: &Env) -> Vec<Vec2> {
    let Self::External {
      generator,
      settings,
    } = self
    else {
      return Vec::new();
    };
    env
      .assets
      .shape_generator(generator)
      .map_or_else(Vec::new, |loaded| {
        loaded.handle_points(|name| settings.get(name).map(|setting| setting.resolve(env)))
      })
  }

  fn is_animated(&self) -> bool {
    match self {
      Self::Circle { radius } => radius.is_animated(),
      Self::Ellipse { rx: a, ry: b }
      | Self::Rect {
        width: a,
        height: b,
      }
      | Self::Diamond {
        width: a,
        height: b,
      } => a.is_animated() || b.is_animated(),
      Self::Chevron {
        width: a,
        height: b,
        notch: c,
      }
      | Self::Star {
        radius: a,
        legs: b,
        leg_width: c,
      }
      | Self::Spiral {
        radius: a,
        turns: b,
        flare: c,
      }
      | Self::Wave {
        width: a,
        height: b,
        runs: c,
        ..
      } => a.is_animated() || b.is_animated() || c.is_animated(),
      Self::Polygon { points } | Self::Polyline { points } => points.iter().any(Prop::is_animated),
      Self::Bezier { points } => points
        .iter()
        .any(|p| p.point.is_animated() || p.handle.is_animated()),
      Self::Text {
        text,
        size,
        width,
        height,
        kerning,
        leading,
        overflow,
        ..
      } => {
        *overflow == TextOverflow::Scroll
          || text.is_animated()
          || [size, width, height, kerning, leading]
            .iter()
            .any(|prop| prop.is_animated())
      }
      // a generator that animates on its own does so whatever the scene's timing, so only its settings count here
      Self::External { settings, .. } => settings.values().any(Prop::is_animated),
    }
  }

  fn read_inputs(&self, inputs: &mut Inputs) {
    match self {
      Self::Circle { radius } => radius.read_inputs(inputs),
      Self::Ellipse { rx: a, ry: b }
      | Self::Rect {
        width: a,
        height: b,
      }
      | Self::Diamond {
        width: a,
        height: b,
      } => [a, b].iter().for_each(|prop| prop.read_inputs(inputs)),
      Self::Chevron {
        width: a,
        height: b,
        notch: c,
      }
      | Self::Star {
        radius: a,
        legs: b,
        leg_width: c,
      }
      | Self::Spiral {
        radius: a,
        turns: b,
        flare: c,
      }
      | Self::Wave {
        width: a,
        height: b,
        runs: c,
        ..
      } => [a, b, c].iter().for_each(|prop| prop.read_inputs(inputs)),
      Self::Polygon { points } | Self::Polyline { points } => {
        points.iter().for_each(|point| point.read_inputs(inputs))
      }
      Self::Bezier { points } => points.iter().for_each(|p| {
        p.point.read_inputs(inputs);
        p.handle.read_inputs(inputs);
      }),
      Self::Text {
        text,
        size,
        width,
        height,
        kerning,
        leading,
        ..
      } => {
        text.read_inputs(inputs);
        [size, width, height, kerning, leading]
          .iter()
          .for_each(|prop| prop.read_inputs(inputs));
      }
      Self::External { settings, .. } => settings
        .values()
        .for_each(|setting| setting.read_inputs(inputs)),
    }
  }

  /// Bounds in local space, before transforms
  pub(crate) fn bounds(&self, env: &Env) -> Bounds {
    match self {
      Self::Circle { .. }
      | Self::Ellipse { .. }
      | Self::Rect { .. }
      | Self::Diamond { .. }
      | Self::Star { .. }
      | Self::Chevron { .. }
      | Self::Spiral { .. }
      | Self::Wave { .. }
      | Self::Text { .. } => {
        let reach = self.reach(env);
        Bounds::new(-reach, reach)
      }
      Self::Polygon { points } | Self::Polyline { points } => {
        bounds_of(points.iter().map(|p| p.resolve(env)))
      }
      // points only, so dragging a handle doesn't move the center that `Rotate` pivots on
      Self::Bezier { points } => bounds_of(points.iter().map(|p| p.point.resolve(env))),
      Self::External { .. } => bounds_of(self.outlines(env).into_iter().flatten()),
    }
  }

  /// Outlines in local space, before transforms: the one outline, or each of a generator's parts
  fn outlines(&self, env: &Env) -> Vec<Vec<Vec2>> {
    match self {
      Self::External { .. } => self
        .generated(env)
        .map_or_else(Vec::new, |generated| generated.parts().to_vec()),
      _ => vec![self.outline(env)],
    }
  }

  /// Outline in local space, before transforms
  fn outline(&self, env: &Env) -> Vec<Vec2> {
    match self {
      Self::Circle { .. } | Self::Ellipse { .. } => (0..ROUND_OUTLINE_POINTS)
        .map(|i| {
          Vec2::from_angle(std::f32::consts::TAU * i as f32 / ROUND_OUTLINE_POINTS as f32)
            * self.reach(env)
        })
        .collect(),
      // text's is its box, as tracing every letter is more than an outline shows
      Self::Rect { .. } | Self::Text { .. } => {
        let reach = self.reach(env);
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
          .map(|(x, y)| Vec2::new(x, y) * reach)
          .to_vec()
      }
      Self::Diamond { .. } => {
        let Vec2 { x, y } = self.reach(env);
        vec![
          Vec2::new(0.0, -y),
          Vec2::new(x, 0.0),
          Vec2::new(0.0, y),
          Vec2::new(-x, 0.0),
        ]
      }
      Self::Star {
        radius,
        legs,
        leg_width,
      } => {
        let radius = radius.resolve(env);
        star_outline(
          whole_count(legs, MAX_LEGS, env),
          radius,
          radius * leg_width.resolve(env) / 2.0,
        )
      }
      Self::Chevron { notch, .. } => {
        let Vec2 { x, y } = self.reach(env);
        let rise = 2.0 * y * unit_fraction(notch, env);
        vec![
          Vec2::new(0.0, -y),
          Vec2::new(x, rise - y),
          Vec2::new(x, y),
          Vec2::new(0.0, y - rise),
          Vec2::new(-x, y),
          Vec2::new(-x, rise - y),
        ]
      }
      // too few points to enclose anything, so it draws nothing
      Self::Polygon { points } if points.len() < 3 => Vec::new(),
      Self::Polygon { points } | Self::Polyline { points } => {
        points.iter().map(|p| p.resolve(env)).collect()
      }
      Self::Bezier { points } => bezier_line(points, env),
      Self::Spiral { turns, flare, .. } => spiral_line(
        self.reach(env).x,
        turns.resolve(env).clamp(0.0, MAX_TURNS),
        flare.resolve(env).max(0.0),
      ),
      Self::Wave { runs, style, .. } => {
        wave_line(self.reach(env), whole_count(runs, MAX_RUNS, env), *style)
      }
      // the first part, for the one outline an editor draws
      Self::External { .. } => self
        .generated(env)
        .and_then(|generated| generated.parts().first().cloned())
        .unwrap_or_default(),
    }
  }

  /// The outline, with which of its points are corners and which of its edges are straight
  fn contour(&self, env: &Env) -> Contour {
    match self {
      Self::Circle { .. }
      | Self::Ellipse { .. }
      | Self::Bezier { .. }
      | Self::Spiral { .. }
      | Self::Wave {
        style: WaveStyle::Smooth,
        ..
      } => Contour::curved(self.outline(env), !self.is_open(env)),
      _ => Contour::straight(self.outline(env), !self.is_open(env)),
    }
  }

  /// The local-space point `phase` of the way along the outline. Round shapes use the angle directly instead of building
  /// the outline polygon, since a sweep runs this for every sample.
  fn along(&self, phase: f32, env: &Env) -> Vec2 {
    match self {
      Self::Circle { .. } | Self::Ellipse { .. } => {
        Vec2::from_angle(std::f32::consts::TAU * phase) * self.reach(env)
      }
      Self::Polyline { .. } | Self::Bezier { .. } | Self::Spiral { .. } | Self::Wave { .. } => {
        along_line(&self.outline(env), phase)
      }
      // along the generator's path, which a scene can only follow when there is one
      Self::External { .. } => match self.generated(env).as_deref().and_then(Generated::followed) {
        Some(path) if path.closed => along_loop(&path.points, phase),
        Some(path) => along_line(&path.points, phase),
        None => Vec2::ZERO,
      },
      _ => along_loop(&self.outline(env), phase),
    }
  }

  /// Whether it's a line, with no inside
  pub(crate) fn is_open(&self, env: &Env) -> bool {
    match self {
      Self::Polyline { .. } | Self::Bezier { .. } | Self::Spiral { .. } | Self::Wave { .. } => true,
      Self::External { .. } => self
        .generated(env)
        .is_some_and(|generated| generated.is_open()),
      _ => false,
    }
  }

  /// Whether what a sweep follows along it has ends, rather than going around: its outline, or a generator's path
  pub(crate) fn is_open_path(&self, env: &Env) -> bool {
    match self {
      Self::External { .. } => self
        .generated(env)
        .as_deref()
        .and_then(Generated::followed)
        .is_some_and(|path| !path.closed),
      _ => self.is_open(env),
    }
  }

  /// Half-extents of a shape that isn't made of points or text. Zero for those that are.
  fn reach(&self, env: &Env) -> Vec2 {
    match self {
      Self::Circle { radius } => Vec2::splat(radius.resolve(env)),
      Self::Ellipse { rx, ry } => Vec2::new(rx.resolve(env), ry.resolve(env)),
      Self::Rect { width, height }
      | Self::Diamond { width, height, .. }
      | Self::Chevron { width, height, .. }
      | Self::Wave { width, height, .. }
      | Self::Text { width, height, .. } => {
        Vec2::new(width.resolve(env), height.resolve(env)) / 2.0
      }
      Self::Star { radius, .. } | Self::Spiral { radius, .. } => {
        Vec2::splat(radius.resolve(env).max(0.0))
      }
      Self::Polygon { .. }
      | Self::Polyline { .. }
      | Self::Bezier { .. }
      | Self::External { .. } => Vec2::ZERO,
    }
  }

  /// The edge with its sizes resolved. `to_scene` is where the shape is drawn, which text's lines are lined up with.
  fn edge(&self, env: &Env, to_scene: Affine2) -> Edge {
    match self {
      Self::Circle { .. } | Self::Ellipse { .. } => Edge::Ellipse(self.reach(env)),
      Self::Rect { .. } => Edge::Rect(self.reach(env)),
      Self::Diamond { .. } | Self::Star { .. } | Self::Chevron { .. } => {
        Edge::Polygon(self.outline(env))
      }
      Self::Polygon { points } => Edge::Polygon(points.iter().map(|p| p.resolve(env)).collect()),
      Self::Text {
        text,
        font,
        size,
        align,
        vertical_align,
        kerning,
        leading,
        overflow,
        ..
      } => match env.assets.font(font) {
        Some(font) => {
          let reach = self.reach(env);
          let moved_to = to_scene
            .matrix2
            .abs_diff_eq(Mat2::IDENTITY, 1e-6)
            .then_some(to_scene.translation);
          let spacing = Vec2::new(kerning.resolve(env), leading.resolve(env));
          Edge::Text(
            layout_text(
              font,
              &text.resolve(env),
              size.resolve(env),
              reach * 2.0,
              *align,
              *vertical_align,
              *overflow,
              spacing,
              moved_to,
              env.elapsed(),
            ),
            reach,
          )
        }
        None => Edge::Empty,
      },
      Self::Polyline { .. } | Self::Bezier { .. } | Self::Spiral { .. } | Self::Wave { .. } => {
        Edge::Line(self.outline(env))
      }
      Self::External { .. } => match self.generated(env) {
        Some(generated) if generated.parts().is_empty() => Edge::Empty,
        Some(generated) if generated.is_open() => Edge::Lines(generated.parts().to_vec()),
        Some(generated) => Edge::Areas(generated.parts().to_vec()),
        None => Edge::Empty,
      },
    }
  }
}

/// A [`Shape`] resolved for one frame, with what covering a sample needs
pub(crate) struct PreparedShape {
  edge: Edge,
  /// Bounds in local space, before transforms
  pub bounds: Bounds,
  /// Scene to local space for the shape itself, without the copies a `Mirror` or `Revolve` makes
  pub to_local: Affine2,
  /// Its copies, from the shape outward, as [`Shape::tiers`] splits them. Never empty.
  tiers: Vec<PreparedTier>,
  /// In order
  strokes: Vec<PreparedStroke>,
  /// How wide the edge and the strokes' bands are softened, in scene units
  feather: f32,
  /// How far the strokes can reach past the shape's own edge
  edge_reach: f32,
  /// In order, the first drawn lowest
  shadows: Vec<PreparedShadow>,
}

impl PreparedShape {
  /// How much of the sample the shape, its strokes, and its shadows cover. `None` if none of them reach it.
  pub(crate) fn cover(&self, at: &Sample) -> Option<Cover> {
    // the nearest copy's distance to each stroke's band
    let mut bands = vec![f32::INFINITY; self.strokes.len()];
    let nearest = self.nearest(
      at.pos,
      at.radius + self.edge_reach + self.feather / 2.0,
      &mut bands,
    );
    let strokes: Vec<(f32, usize)> = bands
      .into_iter()
      .enumerate()
      .map(|(i, band)| (coverage(band, at.radius, self.feather), i))
      .filter(|(amount, _)| *amount > 0.0)
      .collect();
    let shadows: Vec<(f32, Rgba<u8>)> = self
      .shadows
      .iter()
      .filter_map(|shadow| {
        // a line's is the line grown by its spread, so with none it has nothing to cover
        if self.is_line() && shadow.spread <= 0.0 {
          return None;
        }
        let reach = at.radius + self.edge_reach + shadow.reach();
        let (distance, _) = self.nearest(at.pos - shadow.offset, reach, &mut [])?;
        let amount = coverage(distance - shadow.spread, at.radius, shadow.blur);
        (amount > 0.0).then_some((amount, shadow.color))
      })
      .collect();
    let (amount, local) = nearest.map_or((0.0, Vec2::ZERO), |(distance, local)| {
      // a line has no inside to cover
      let amount = if self.is_line() {
        0.0
      } else {
        coverage(distance, at.radius, self.feather)
      };
      (amount, local)
    });
    (amount > 0.0 || !strokes.is_empty() || !shadows.is_empty()).then_some(Cover {
      amount,
      local,
      strokes,
      shadows,
    })
  }

  fn is_line(&self) -> bool {
    matches!(self.edge, Edge::Line(_) | Edge::Lines(_))
  }

  /// The signed distance at `pos` to the edge of the nearest copy, and where `pos` is in that copy's local space. Each
  /// stroke's distance to its band, from the nearest copy to it, goes in `bands`, which can be left empty. Copies whose
  /// box, grown by `reach`, is away from `pos` are skipped, and `None` if every one is.
  fn nearest(&self, pos: Vec2, reach: f32, bands: &mut [f32]) -> Option<(f32, Vec2)> {
    let mut nearest: Option<(f32, Vec2)> = None;
    let mut found = |distance: f32, local: Vec2| {
      for (band, stroke) in bands.iter_mut().zip(&self.strokes) {
        *band = band.min(stroke.band(distance));
      }
      if nearest.is_none_or(|(nearest, _)| distance < nearest) {
        nearest = Some((distance, local));
      }
    };
    let outermost = Within {
      to_here: Affine2::IDENTITY,
      cut: f32::NEG_INFINITY,
    };
    self.each_copy(self.tiers.len() - 1, pos, outermost, reach, &mut found);
    nearest
  }

  /// Calls `found` for each copy of the shape near `pos`, with the signed distance to its edge in scene units and where
  /// `pos` is in its local space. `pos` is in the space the copies of `tier` are placed in, which `within` describes.
  fn each_copy(
    &self,
    tier: usize,
    pos: Vec2,
    within: Within,
    reach: f32,
    found: &mut dyn FnMut(f32, Vec2),
  ) {
    let PreparedTier { repeat, copies } = &self.tiers[tier];
    let near = reach * stretch(&within.to_here);
    for copy in copies {
      if !copy.reach.grown(near).contains(pos) {
        continue;
      }
      let inside = copy.to_local.transform_point2(pos);
      let to_inside = copy.to_local * within.to_here;
      // on the kept side of every cut so far, so the farthest of them
      let cut = copy.cuts.iter().fold(within.cut, |distance, cut| {
        distance.max(cut.scene_distance(pos, &within.to_here))
      });
      match repeat {
        Some(repeat) if tier > 0 => {
          for offset in repeat.offsets(inside, reach * stretch(&to_inside)) {
            let within = Within {
              to_here: Affine2::from_translation(-offset) * to_inside,
              cut,
            };
            self.each_copy(tier - 1, inside - offset, within, reach, found);
          }
        }
        _ => {
          let (distance, gradient) = self.edge.distance(inside);
          // inside the edge as well as the cuts
          found(
            scene_distance(distance, gradient, &to_inside).max(cut),
            inside,
          );
        }
      }
    }
  }
}

/// Where a [`Shape`] covers in one frame, from [`Shape::covering`]
pub struct Covering {
  /// `None` for a collapsed shape, which covers nothing
  shape: Option<PreparedShape>,
}

impl Covering {
  /// Whether the shape covers at least half of a sample. Its strokes and shadows aren't part of it.
  pub fn covers(&self, at: &Sample) -> bool {
    self
      .shape
      .as_ref()
      .and_then(|shape| shape.cover(at))
      .is_some_and(|cover| cover.amount >= 0.5)
  }
}

/// How much of a sample a [`PreparedShape`] covers
pub(crate) struct Cover {
  /// How much the shape covers, 0 to 1
  pub amount: f32,
  /// The sample's position in the local space of the copy nearest it
  pub local: Vec2,
  /// Each stroke that covers some of the sample, in order: how much, and which stroke it is, counting only strokes
  pub strokes: Vec<(f32, usize)>,
  /// Each shadow that covers some of the sample, in order, to be drawn under the shape: how much, and its color
  pub shadows: Vec<(f32, Rgba<u8>)>,
}

/// One tier of a [`PreparedShape`]'s copies
struct PreparedTier {
  /// How what's inside each copy repeats. `None` for the first tier, and for a shape with no `Repeat`.
  repeat: Option<Repeat>,
  /// Each copy that's drawn, the shape itself first
  copies: Vec<PreparedCopy>,
}

/// One copy in a [`PreparedTier`], of the shape or of the tier before
struct PreparedCopy {
  /// From the space the tier's copies are placed in to the copy's own
  to_local: Affine2,
  /// In the space the tier's copies are placed in
  cuts: Vec<Cut>,
  /// How far what's inside it reaches in the space the tier's copies are placed in, before strokes, feathers, and
  /// shadows reach past that. Without end along an axis it's repeated on.
  reach: Bounds,
}

/// How a tier's contents repeat inside each of its copies
struct Repeat {
  /// How far apart on each axis, 0 for an axis that isn't repeated
  spacing: Vec2,
  /// How far one of them reaches. Along an axis where that's without end, it isn't repeated any further.
  tile: Bounds,
}

impl Repeat {
  /// How far along an axis the copies either side of the nearest are looked at, for a shape bigger than its spacing
  const NEIGHBORS: f32 = 2.0;

  /// The offset of each repeat that comes within `near` of `pos`
  fn offsets(&self, pos: Vec2, near: f32) -> impl Iterator<Item = Vec2> + use<> {
    let (tile, spacing) = (self.tile, self.spacing);
    let nearest = ((pos - tile.center()) / spacing).round();
    // the repeats whose tile, grown by `near`, has `pos` in it
    let first = ((pos - tile.max - near) / spacing).ceil();
    let last = ((pos - tile.min + near) / spacing).floor();
    let repeated = spacing.cmpgt(Vec2::ZERO) & tile.size().is_finite_mask();
    Self::lattice(
      Vec2::select(repeated, first.max(nearest - Self::NEIGHBORS), Vec2::ZERO),
      Vec2::select(repeated, last.min(nearest + Self::NEIGHBORS), Vec2::ZERO),
      spacing,
    )
  }

  /// Each whole step from `first` to `last` on both axes, times `spacing`
  fn lattice(first: Vec2, last: Vec2, spacing: Vec2) -> impl Iterator<Item = Vec2> + use<> {
    let steps = |first: f32, last: f32| first as i32..=last as i32;
    steps(first.y, last.y).flat_map(move |y| {
      steps(first.x, last.x).map(move |x| Vec2::new(x as f32, y as f32) * spacing)
    })
  }
}

/// The space a tier's copies are placed in, on the way from the scene to one copy of the shape
#[derive(Clone, Copy)]
struct Within {
  /// From scene space
  to_here: Affine2,
  /// The farthest out of every cut passed on the way, in scene units
  cut: f32,
}

/// The copies a shape's transforms place between one `Repeat` and the next
struct Tier {
  placed: Vec<Placement>,
  /// How far apart what's inside each copy repeats. `None` for the first tier, and for a shape with no `Repeat`.
  spacing: Option<Vec2>,
}

/// Where one copy of a shape is drawn, from local to scene space, and what's cut from it in scene space
struct Placement {
  to_scene: Affine2,
  cuts: Vec<Cut>,
}

impl Placement {
  /// The shape where it is, with nothing cut
  fn unmoved() -> Self {
    Self {
      to_scene: Affine2::IDENTITY,
      cuts: Vec::new(),
    }
  }

  /// This copy as it is inside `outer`, a copy of everything this one is part of
  fn placed(&self, outer: &Placement) -> Self {
    let mut placed = self.moved(outer.to_scene);
    placed.cuts.extend(outer.cuts.iter().copied());
    placed
  }

  /// The same copy, and its cuts, moved on by `affine`
  fn moved(&self, affine: Affine2) -> Self {
    Self {
      to_scene: affine * self.to_scene,
      cuts: self
        .cuts
        .iter()
        .map(|cut| cut.transformed(affine))
        .collect(),
    }
  }
}

/// A shape's edge in local space, with its sizes resolved
enum Edge {
  Ellipse(Vec2),
  Rect(Vec2),
  Polygon(Vec<Vec2>),
  /// Laid out in a box, with half its width and height, that it's cut off at
  Text(TextOutline, Vec2),
  /// A polyline or bezier, which has no inside, so its distance is never negative
  Line(Vec<Vec2>),
  /// A generator's polygons, covered as one: inside any of them is inside
  Areas(Vec<Vec<Vec2>>),
  /// A generator's lines, which have no inside
  Lines(Vec<Vec<Vec2>>),
  /// Text with no font, or a generator with nothing to draw, which draws nothing
  Empty,
}

impl Edge {
  /// Signed distance to the edge (negative inside), and its gradient
  fn distance(&self, p: Vec2) -> (f32, Vec2) {
    match self {
      Self::Ellipse(reach) => ellipse_distance(*reach, p),
      Self::Rect(reach) => rect_distance(*reach, p),
      Self::Polygon(points) => polygon_distance(points, p),
      // inside the letters and inside the box, so the farther of the two
      Self::Text(outline, reach) => {
        let (text, frame) = (outline.distance(p), rect_distance(*reach, p));
        if frame.0 > text.0 { frame } else { text }
      }
      Self::Line(points) => line_distance(points, p),
      // the nearest of them, which is the union's edge outside them all, and inside the one reached in deepest
      Self::Areas(parts) => nearest_part(parts, |points| polygon_distance(points, p)),
      Self::Lines(parts) => nearest_part(parts, |points| line_distance(points, p)),
      Self::Empty => (f32::INFINITY, Vec2::X),
    }
  }

  /// A box around everything inside the edge. Wider than the shape's bounds when a transform reshapes it, such as a
  /// `Bulge`.
  fn extent(&self) -> Bounds {
    let around = |reach: Vec2| Bounds::new(-reach, reach);
    match self {
      Self::Ellipse(reach) | Self::Rect(reach) => around(reach.abs()),
      Self::Polygon(points) | Self::Line(points) => bounds_of(points.iter().copied()),
      Self::Areas(parts) | Self::Lines(parts) => bounds_of(parts.iter().flatten().copied()),
      Self::Text(outline, reach) => {
        let extent = outline.extent();
        Bounds::new(extent.min.max(-*reach), extent.max.min(*reach))
      }
      Self::Empty => Bounds::new(Vec2::ZERO, Vec2::ZERO),
    }
  }
}

/// The least of each part's signed distance, with its gradient
fn nearest_part(parts: &[Vec<Vec2>], distance: impl Fn(&[Vec2]) -> (f32, Vec2)) -> (f32, Vec2) {
  parts
    .iter()
    .map(|points| distance(points))
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .unwrap_or((f32::INFINITY, Vec2::X))
}

fn bounds_of(mut points: impl Iterator<Item = Vec2>) -> Bounds {
  let Some(first) = points.next() else {
    return Bounds::new(Vec2::ZERO, Vec2::ZERO);
  };
  points.fold(Bounds::new(first, first), |rect, p| {
    Bounds::new(rect.min.min(p), rect.max.max(p))
  })
}

/// The point `phase` of the way around a closed polygon, by distance
fn along_loop(points: &[Vec2], phase: f32) -> Vec2 {
  let closed: Vec<Vec2> = points.iter().chain(points.first()).copied().collect();
  along_line(&closed, phase)
}

/// The point `phase` of the way along an open polyline, by distance
fn along_line(points: &[Vec2], phase: f32) -> Vec2 {
  let edges = || points.windows(2).map(|edge| (edge[0], edge[1]));
  let mut left = phase * edges().map(|(a, b)| a.distance(b)).sum::<f32>();
  for (a, b) in edges() {
    let length = a.distance(b);
    if left <= length && length > 0.0 {
      return a.lerp(b, left / length);
    }
    left -= length;
  }
  points.last().copied().unwrap_or_default()
}

/// Flattens a bezier into a polyline
fn bezier_line(points: &[BezierPoint], env: &Env) -> Vec<Vec2> {
  let resolved: Vec<(Vec2, Vec2)> = points
    .iter()
    .map(|p| (p.point.resolve(env), p.handle.resolve(env)))
    .collect();
  let stretches = resolved.windows(2).flat_map(|stretch| {
    let ((from, leaving), (to, arriving)) = (stretch[0], stretch[1]);
    (1..=BEZIER_STEPS).map(move |step| {
      cubic(
        [from, from + leaving, to - arriving, to],
        step as f32 / BEZIER_STEPS as f32,
      )
    })
  });
  resolved
    .first()
    .map(|(first, _)| *first)
    .into_iter()
    .chain(stretches)
    .collect()
}

/// The point at `t` on a cubic bezier (de Casteljau)
pub(crate) fn cubic([a, b, c, d]: [Vec2; 4], t: f32) -> Vec2 {
  let (e, f, g) = (a.lerp(b, t), b.lerp(c, t), c.lerp(d, t));
  e.lerp(f, t).lerp(f.lerp(g, t), t)
}

/// Converts a local-space signed distance to scene units, using its gradient. Exact under uniform scale; under
/// non-uniform scale it's only accurate near the edge, which is all coverage needs.
fn scene_distance(distance: f32, gradient: Vec2, to_local: &Affine2) -> f32 {
  let stretch = (to_local.matrix2.transpose() * gradient).length();
  if stretch > f32::EPSILON {
    distance / stretch
  } else {
    distance
  }
}

/// The most `affine` stretches a length by, in any direction
fn stretch(affine: &Affine2) -> f32 {
  let (x, y) = (affine.matrix2.x_axis, affine.matrix2.y_axis);
  let squares = x.length_squared() + y.length_squared();
  let determinant = affine.matrix2.determinant();
  ((squares
    + (squares * squares - 4.0 * determinant * determinant)
      .max(0.0)
      .sqrt())
    / 2.0)
    .sqrt()
}

/// Anti-aliased coverage: a linear ramp across the sample's radius, so a sample centered on the edge is half covered.
/// A `feather` widens the ramp by its width and eases both ends of it, as a blur does.
fn coverage(distance: f32, radius: f32, feather: f32) -> f32 {
  let across = 2.0 * radius + feather;
  if across <= 0.0 {
    return if distance <= 0.0 { 1.0 } else { 0.0 };
  }
  let amount = (0.5 - distance / across).clamp(0.0, 1.0);
  if feather > 0.0 {
    amount * amount * (3.0 - 2.0 * amount)
  } else {
    amount
  }
}

/// Approximate signed distance to an ellipse's edge, as a fraction of its radius, with its gradient. Accurate near the
/// edge once divided by the gradient's length (see `scene_distance`).
fn ellipse_distance(reach: Vec2, p: Vec2) -> (f32, Vec2) {
  if reach.min_element() <= 0.0 {
    return (f32::INFINITY, Vec2::X);
  }
  let along = p / reach;
  (along.length() - 1.0, along.normalize_or(Vec2::X) / reach)
}

/// Text's kerning or leading when a file leaves it out
fn no_spacing() -> Prop<f32> {
  Prop::Fixed(0.0)
}

fn whole_count(count: &Prop<f32>, max: f32, env: &Env) -> u32 {
  count.resolve_truncated(env).floor().clamp(0.0, max) as u32
}

/// A [`ShapeNode::Spiral`]'s line, from the origin out to `radius`
fn spiral_line(radius: f32, turns: f32, flare: f32) -> Vec<Vec2> {
  if radius <= 0.0 || turns <= 0.0 {
    return Vec::new();
  }
  // how far out it is `t` of the way along, from 0 to 1, growing by `1 + flare` a turn. Worked from the outer end in,
  // as growing from the inner one overflows for a spiral of many turns that flares a lot.
  let growth = turns * (1.0 + flare).ln();
  let out = |t: f32| {
    if growth < 1e-4 {
      t
    } else {
      ((growth * (t - 1.0)).exp() - (-growth).exp()) / (1.0 - (-growth).exp())
    }
  };
  let steps = (turns * ROUND_OUTLINE_POINTS as f32).ceil() as usize;
  (0..=steps)
    .map(|step| {
      let t = step as f32 / steps as f32;
      let angle = -std::f32::consts::FRAC_PI_2 - std::f32::consts::TAU * turns * (1.0 - t);
      Vec2::from_angle(angle) * radius * out(t)
    })
    .collect()
}

/// A [`ShapeNode::Wave`]'s line across a box out to `reach` either side of the origin, starting at its bottom left
fn wave_line(reach: Vec2, runs: u32, style: WaveStyle) -> Vec<Vec2> {
  if runs == 0 {
    return Vec::new();
  }
  let bottom_first = |run: u32| if run % 2 == 0 { reach.y } else { -reach.y };
  if style == WaveStyle::Square {
    // each run is a column, the first and last on the box's sides, joined along them
    return (0..runs)
      .flat_map(|run| {
        let x = match runs {
          1 => 0.0,
          _ => -reach.x + 2.0 * reach.x * run as f32 / (runs - 1) as f32,
        };
        [
          Vec2::new(x, bottom_first(run)),
          Vec2::new(x, bottom_first(run + 1)),
        ]
      })
      .collect();
  }
  // where each run starts and ends, on one side or the other
  let side = |run: u32| {
    let x = -reach.x + 2.0 * reach.x * run as f32 / runs as f32;
    Vec2::new(x, bottom_first(run))
  };
  let mut points = vec![side(0)];
  for run in 0..runs {
    let (from, to) = (side(run), side(run + 1));
    match style {
      WaveStyle::Smooth => points.extend((1..=WAVE_STEPS).map(|step| {
        let t = step as f32 / WAVE_STEPS as f32;
        let eased = (1.0 - (std::f32::consts::PI * t).cos()) / 2.0;
        Vec2::new(
          from.x + (to.x - from.x) * t,
          from.y + (to.y - from.y) * eased,
        )
      })),
      WaveStyle::Zigzag | WaveStyle::Square => points.push(to),
    }
  }
  points
}

fn unit_fraction(fraction: &Prop<f32>, env: &Env) -> f32 {
  fraction.resolve(env).clamp(0.0, 1.0)
}

/// Each leg's tip, then where its side meets the next leg's, going clockwise from the leg that points up. `side` is
/// half a leg's width. One leg has no neighbor, so it's a triangle with its base across the origin.
fn star_outline(legs: u32, radius: f32, side: f32) -> Vec<Vec2> {
  if legs == 0 || radius <= 0.0 {
    return Vec::new();
  }
  let up = -std::f32::consts::FRAC_PI_2;
  let share = std::f32::consts::TAU / legs as f32;
  if legs == 1 {
    return vec![
      Vec2::new(-side, 0.0),
      Vec2::new(0.0, -radius),
      Vec2::new(side, 0.0),
    ];
  }
  // a leg's side runs from `side` across the origin to its tip, so it crosses the line halfway to the next leg where
  // `cos / radius + sin / side` reaches 1 over the distance out
  let half = share / 2.0;
  let between = if side > 0.0 {
    1.0 / (half.cos() / radius + half.sin() / side)
  } else {
    0.0
  };
  (0..legs)
    .flat_map(|leg| {
      let angle = up + leg as f32 * share;
      [
        Vec2::from_angle(angle) * radius,
        Vec2::from_angle(angle + half) * between,
      ]
    })
    .collect()
}

/// A closed outline with the part on the far side of `cut` taken off (Sutherland–Hodgman)
fn clipped(outline: &[Vec2], cut: &Cut) -> Vec<Vec2> {
  let mut kept = Vec::with_capacity(outline.len() + 1);
  for (i, &to) in outline.iter().enumerate() {
    let from = outline[(i + outline.len() - 1) % outline.len()];
    let (from_distance, to_distance) = (cut.distance(from), cut.distance(to));
    if (from_distance <= 0.0) != (to_distance <= 0.0) {
      kept.push(from.lerp(to, from_distance / (from_distance - to_distance)));
    }
    if to_distance <= 0.0 {
      kept.push(to);
    }
  }
  kept
}

fn rect_distance(reach: Vec2, p: Vec2) -> (f32, Vec2) {
  if reach.min_element() <= 0.0 {
    return (f32::INFINITY, Vec2::X);
  }
  let past = p.abs() - reach;
  let side = Vec2::new(p.x.signum(), p.y.signum());
  if past.max_element() > 0.0 {
    let outside = past.max(Vec2::ZERO);
    return (outside.length(), (outside * side).normalize_or(Vec2::X));
  }
  if past.x > past.y {
    (past.x, Vec2::X * side.x)
  } else {
    (past.y, Vec2::Y * side.y)
  }
}

fn polygon_distance(points: &[Vec2], p: Vec2) -> (f32, Vec2) {
  if points.len() < 3 {
    return (f32::INFINITY, Vec2::X);
  }

  let mut nearest = p - points[0];
  let mut nearest_sq = nearest.length_squared();
  let mut sign = 1.0;

  let mut j = points.len() - 1;
  for i in 0..points.len() {
    let (a, b) = (points[i], points[j]);
    let edge = b - a;
    let to_p = p - a;

    let length_sq = edge.length_squared();
    let along = if length_sq > 0.0 {
      (to_p.dot(edge) / length_sq).clamp(0.0, 1.0)
    } else {
      0.0
    };
    let offset = to_p - edge * along;
    if offset.length_squared() < nearest_sq {
      nearest = offset;
      nearest_sq = offset.length_squared();
    }

    // flip the sign each time a ray from p crosses an edge
    let crosses = [p.y >= a.y, p.y < b.y, edge.x * to_p.y > edge.y * to_p.x];
    if crosses.iter().all(|c| *c) || crosses.iter().all(|c| !*c) {
      sign = -sign;
    }
    j = i;
  }

  (
    sign * nearest_sq.sqrt(),
    sign * nearest.normalize_or(Vec2::X),
  )
}

/// Distance to an open polyline, never negative, and its gradient. A single point is a dot, and no points are nothing.
fn line_distance(points: &[Vec2], p: Vec2) -> (f32, Vec2) {
  let Some(first) = points.first() else {
    return (f32::INFINITY, Vec2::X);
  };
  let mut nearest = p - *first;
  for stretch in points.windows(2) {
    let (a, b) = (stretch[0], stretch[1]);
    let (edge, to_p) = (b - a, p - a);
    let length_sq = edge.length_squared();
    let along = if length_sq > 0.0 {
      (to_p.dot(edge) / length_sq).clamp(0.0, 1.0)
    } else {
      0.0
    };
    let offset = to_p - edge * along;
    if offset.length_squared() < nearest.length_squared() {
      nearest = offset;
    }
  }
  (nearest.length(), nearest.normalize_or(Vec2::X))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::animation::{Curve, Cycle};
  use crate::scene::value::tests::env;
  use crate::scene::{
    Color, ColorAdjust, Fill, FillNode, Key, Keyframes, StrokeAlign, Transform, Variables,
  };

  fn square() -> ShapeNode {
    rect_polygon(1.0, 1.0)
  }

  fn rect_polygon(width: f32, height: f32) -> ShapeNode {
    ShapeNode::Polygon {
      points: [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
        .into_iter()
        .map(|(x, y)| Vec2::new(x * width, y * height).into())
        .collect(),
    }
  }

  fn covered(shape: &Shape, x: f32, y: f32, radius: f32) -> f32 {
    let variables = Variables::new();
    let at = Sample::new(Vec2::new(x, y), radius);
    shape
      .prepare(&env(0.0, &variables))
      .and_then(|shape| shape.cover(&at))
      .map_or(0.0, |cover| cover.amount)
  }

  #[test]
  fn circle_covers_inside_and_not_outside() {
    let circle = Shape::new(ShapeNode::circle(0.5)).transform(Transform::Scale(10.0.into()));
    assert_eq!(covered(&circle, 0.0, 0.0, 0.5), 1.0);
    assert_eq!(covered(&circle, 4.0, 0.0, 0.5), 1.0);
    assert_eq!(covered(&circle, 6.0, 0.0, 0.5), 0.0);
  }

  #[test]
  fn edge_through_a_sample_covers_it_partially() {
    let circle = Shape::new(ShapeNode::circle(0.5)).transform(Transform::Scale(10.0.into()));
    assert!((covered(&circle, 5.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((covered(&circle, 5.25, 0.0, 0.5) - 0.25).abs() < 1e-5);
  }

  #[test]
  fn an_ellipse_edge_is_in_scene_units() {
    let ellipse = Shape::new(ShapeNode::Ellipse {
      rx: 10.0.into(),
      ry: 2.0.into(),
    });
    assert!((covered(&ellipse, 10.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((covered(&ellipse, 0.0, 2.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((covered(&ellipse, 10.25, 0.0, 0.5) - 0.25).abs() < 1e-5);
  }

  #[test]
  fn a_polygon_covers_its_inside() {
    let rect = Shape::new(rect_polygon(10.0, 4.0));
    assert_eq!(covered(&rect, 0.0, 0.0, 0.5), 1.0);
    assert_eq!(covered(&rect, 4.0, 1.5, 0.5), 1.0);
    assert_eq!(covered(&rect, 0.0, 3.0, 0.5), 0.0);
    assert!((covered(&rect, 5.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
  }

  #[test]
  fn polygon_winding_does_not_matter() {
    let ShapeNode::Polygon { mut points } = square() else {
      unreachable!()
    };
    points.reverse();
    let shape = Shape::new(ShapeNode::Polygon { points });
    assert_eq!(covered(&shape, 0.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 1.0, 0.0, 0.1), 0.0);
  }

  #[test]
  fn polygon_bounds() {
    let variables = Variables::new();
    let triangle = ShapeNode::Polygon {
      points: vec![
        Vec2::new(0.0, 0.0).into(),
        Vec2::new(4.0, 1.0).into(),
        Vec2::new(1.0, 3.0).into(),
      ],
    };
    assert_eq!(
      triangle.bounds(&env(0.0, &variables)),
      Bounds::new(Vec2::ZERO, Vec2::new(4.0, 3.0))
    );
  }

  #[test]
  fn an_ellipses_radii_are_up_and_down_then_side_to_side() {
    let ellipse = Shape::new(ShapeNode::Ellipse {
      rx: 10.0.into(),
      ry: 2.0.into(),
    });
    assert_eq!(covered(&ellipse, 9.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&ellipse, 0.0, 3.0, 0.1), 0.0);
    assert!((covered(&ellipse, 10.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((covered(&ellipse, 0.0, 2.0, 0.5) - 0.5).abs() < 1e-5);
  }

  #[test]
  fn an_ellipse_with_no_radius_draws_nothing() {
    let ellipse = Shape::new(ShapeNode::Ellipse {
      rx: 10.0.into(),
      ry: 0.0.into(),
    });
    assert_eq!(covered(&ellipse, 0.0, 0.0, 0.5), 0.0);
  }

  fn stroke(width: f32, align: StrokeAlign) -> ShapeAdjust {
    ShapeAdjust::Stroke {
      width: width.into(),
      align,
      fill: Fill::new(FillNode::Solid(Color(Rgba([255, 0, 0, 255])).into())),
    }
  }

  fn stroked(shape: ShapeNode, width: f32, align: StrokeAlign) -> Shape {
    Shape::new(shape).adjust(stroke(width, align))
  }

  /// How much of the sample the shape's first stroke covers
  fn banded(shape: &Shape, x: f32, y: f32, radius: f32) -> f32 {
    let variables = Variables::new();
    let at = Sample::new(Vec2::new(x, y), radius);
    shape
      .prepare(&env(0.0, &variables))
      .and_then(|shape| shape.cover(&at))
      .and_then(|cover| cover.strokes.first().map(|(amount, _)| *amount))
      .unwrap_or(0.0)
  }

  fn ring(radius: f32, thickness: f32) -> Shape {
    stroked(ShapeNode::circle(radius), thickness, StrokeAlign::Outside)
  }

  #[test]
  fn a_circle_reaches_its_radius_every_way() {
    let variables = Variables::new();
    let circle = ShapeNode::circle(3.0);
    assert_eq!(
      circle.bounds(&env(0.0, &variables)),
      Bounds::new(Vec2::splat(-3.0), Vec2::splat(3.0))
    );
  }

  #[test]
  fn a_stroke_covers_its_band_and_leaves_the_shape_whole() {
    let band = ring(4.0, 2.0);
    assert_eq!(banded(&band, 0.0, 0.0, 0.1), 0.0);
    assert_eq!(banded(&band, 3.0, 0.0, 0.1), 0.0);
    assert_eq!(banded(&band, 0.0, 5.0, 0.1), 1.0);
    assert_eq!(banded(&band, 7.0, 0.0, 0.1), 0.0);
    assert!((banded(&band, 4.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((banded(&band, 6.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert_eq!(covered(&band, 0.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&band, 5.0, 0.0, 0.1), 0.0);
  }

  #[test]
  fn a_stroke_is_aligned_inside_across_or_outside_the_edge() {
    let rect = || ShapeNode::Rect {
      width: 20.0.into(),
      height: 20.0.into(),
    };
    for (align, from, to) in [
      (StrokeAlign::Inside, 8.0, 10.0),
      (StrokeAlign::Centered, 9.0, 11.0),
      (StrokeAlign::Outside, 10.0, 12.0),
    ] {
      let band = stroked(rect(), 2.0, align);
      assert_eq!(banded(&band, (from + to) / 2.0, 0.0, 0.1), 1.0, "{align:?}");
      assert_eq!(banded(&band, from - 0.5, 0.0, 0.1), 0.0, "{align:?}");
      assert_eq!(banded(&band, to + 0.5, 0.0, 0.1), 0.0, "{align:?}");
    }
  }

  #[test]
  fn a_stroke_is_in_scene_units_however_the_shape_is_scaled() {
    let band = stroked(ShapeNode::circle(0.4), 2.0, StrokeAlign::Outside)
      .transform(Transform::Scale(10.0.into()));
    assert!((banded(&band, 4.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((banded(&band, 6.25, 0.0, 0.5) - 0.25).abs() < 1e-5);
  }

  #[test]
  fn a_stroke_with_no_width_draws_nothing() {
    assert_eq!(banded(&ring(4.0, 0.0), 4.0, 0.0, 0.5), 0.0);
  }

  #[test]
  fn a_stroke_outlines_each_copy() {
    // two circles that overlap, so the edge of one is inside the other
    let shape = dot((1.5, 0.0), mirror((0.0, 0.0), 0.0)).adjust(stroke(0.5, StrokeAlign::Centered));
    assert_eq!(banded(&shape, -0.5, 0.0, 0.1), 1.0);
    assert_eq!(banded(&shape, 0.5, 0.0, 0.1), 1.0);
    assert_eq!(banded(&shape, 0.0, 0.0, 0.1), 0.0);
  }

  #[test]
  fn a_stroke_is_covered_apart_from_the_shape() {
    let variables = Variables::new();
    let shape = ring(4.0, 2.0).prepare(&env(0.0, &variables)).unwrap();
    let inside = shape.cover(&Sample::new(Vec2::ZERO, 0.1)).unwrap();
    assert_eq!((inside.amount, inside.strokes), (1.0, vec![]));
    let band = shape.cover(&Sample::new(Vec2::new(5.0, 0.0), 0.1)).unwrap();
    assert_eq!((band.amount, band.strokes), (0.0, vec![(1.0, 0)]));
    assert!(
      shape
        .cover(&Sample::new(Vec2::new(7.0, 0.0), 0.1))
        .is_none()
    );
  }

  #[test]
  fn each_stroke_runs_along_the_shapes_edge() {
    let variables = Variables::new();
    let shape = ring(4.0, 2.0)
      .adjust(stroke(0.5, StrokeAlign::Outside))
      .prepare(&env(0.0, &variables))
      .unwrap();
    let both = shape
      .cover(&Sample::new(Vec2::new(4.25, 0.0), 0.1))
      .unwrap();
    assert_eq!(both.strokes, vec![(1.0, 0), (1.0, 1)]);
    let wide = shape.cover(&Sample::new(Vec2::new(5.5, 0.0), 0.1)).unwrap();
    assert_eq!(wide.strokes, vec![(1.0, 0)]);
  }

  #[test]
  fn a_stroke_can_be_animated() {
    let grows = Prop::Keyframes(Keyframes {
      keys: vec![Key::new(0.0, 1.0, Curve::Linear)],
      cycle: Cycle::Once,
    });
    assert!(
      Shape::new(ShapeNode::circle(1.0))
        .adjust(ShapeAdjust::Stroke {
          width: grows,
          align: StrokeAlign::Centered,
          fill: Fill::new(FillNode::Solid(Color(Rgba([255, 0, 0, 255])).into())),
        })
        .is_animated()
    );
    let fades = Prop::Keyframes(Keyframes {
      keys: vec![Key::new(0.0, 1.0, Curve::Linear)],
      cycle: Cycle::Once,
    });
    assert!(
      Shape::new(ShapeNode::circle(1.0))
        .adjust(ShapeAdjust::Stroke {
          width: 1.0.into(),
          align: StrokeAlign::Centered,
          fill: Fill::new(FillNode::Solid(Color(Rgba([255, 0, 0, 255])).into()))
            .adjust(ColorAdjust::Opacity(fades)),
        })
        .is_animated()
    );
    assert!(!ring(4.0, 2.0).is_animated());
  }

  fn feathered(shape: Shape, width: f32) -> Shape {
    shape.adjust(ShapeAdjust::Feather {
      width: width.into(),
    })
  }

  #[test]
  fn a_feather_softens_the_edge_across_its_width() {
    let soft = feathered(Shape::new(ShapeNode::circle(10.0)), 4.0);
    assert_eq!(covered(&soft, 0.0, 0.0, 0.0), 1.0);
    assert_eq!(covered(&soft, 8.0, 0.0, 0.0), 1.0);
    assert!((covered(&soft, 10.0, 0.0, 0.0) - 0.5).abs() < 1e-5);
    let (inner, outer) = (
      covered(&soft, 9.0, 0.0, 0.0),
      covered(&soft, 11.0, 0.0, 0.0),
    );
    assert!(inner > 0.5 && inner < 1.0, "{inner}");
    assert!((inner + outer - 1.0).abs() < 1e-5, "{inner} and {outer}");
    assert_eq!(covered(&soft, 12.0, 0.0, 0.0), 0.0);
  }

  #[test]
  fn a_feather_eases_out_rather_than_stopping_short() {
    let soft = feathered(Shape::new(ShapeNode::circle(10.0)), 4.0);
    let near_end = covered(&soft, 11.8, 0.0, 0.0);
    // linear would be 0.05; eased is far less
    assert!(near_end > 0.0 && near_end < 0.01, "{near_end}");
  }

  #[test]
  fn a_feather_is_in_scene_units_however_the_shape_is_scaled() {
    let soft = feathered(
      Shape::new(ShapeNode::circle(1.0)).transform(Transform::Scale(10.0.into())),
      4.0,
    );
    assert!(covered(&soft, 11.9, 0.0, 0.0) > 0.0);
    assert_eq!(covered(&soft, 12.1, 0.0, 0.0), 0.0);
  }

  #[test]
  fn feathers_add_up() {
    let twice = feathered(feathered(Shape::new(ShapeNode::circle(10.0)), 2.0), 2.0);
    let once = feathered(Shape::new(ShapeNode::circle(10.0)), 4.0);
    for x in [8.5, 9.5, 10.5, 11.5] {
      assert_eq!(covered(&twice, x, 0.0, 0.1), covered(&once, x, 0.0, 0.1));
    }
  }

  #[test]
  fn a_feather_softens_strokes() {
    let soft = feathered(ring(4.0, 2.0), 1.0);
    assert!((banded(&soft, 6.0, 0.0, 0.0) - 0.5).abs() < 1e-5);
    assert!(banded(&soft, 6.4, 0.0, 0.0) > 0.0);
    assert_eq!(banded(&soft, 6.6, 0.0, 0.0), 0.0);
  }

  fn shadowed(shape: Shape, offset: (f32, f32), blur: f32, spread: f32) -> PreparedShape {
    let variables = Variables::new();
    shape
      .adjust(ShapeAdjust::Shadow {
        offset: Vec2::new(offset.0, offset.1).into(),
        blur: blur.into(),
        spread: spread.into(),
        color: Color(Rgba([0, 0, 255, 255])).into(),
      })
      .prepare(&env(0.0, &variables))
      .unwrap()
  }

  /// How much of a point the shape covers and how much its first shadow does
  fn covers(shape: &PreparedShape, x: f32, y: f32) -> (f32, f32) {
    shape
      .cover(&Sample::new(Vec2::new(x, y), 0.0))
      .map_or((0.0, 0.0), |cover| {
        (
          cover.amount,
          cover.shadows.first().map_or(0.0, |shadow| shadow.0),
        )
      })
  }

  #[test]
  fn a_shadow_with_no_offset_is_a_glow_grown_by_its_spread() {
    let glow = shadowed(Shape::new(ShapeNode::circle(10.0)), (0.0, 0.0), 0.0, 2.0);
    assert_eq!(covers(&glow, 0.0, 0.0), (1.0, 1.0));
    assert_eq!(covers(&glow, 11.0, 0.0), (0.0, 1.0));
    assert_eq!(covers(&glow, 0.0, -11.9), (0.0, 1.0));
    assert_eq!(covers(&glow, 12.1, 0.0), (0.0, 0.0));
  }

  #[test]
  fn a_shadow_is_moved_by_its_offset() {
    let shadow = shadowed(Shape::new(ShapeNode::circle(10.0)), (5.0, 3.0), 0.0, 0.0);
    assert_eq!(covers(&shadow, 14.0, 3.0), (0.0, 1.0));
    assert_eq!(covers(&shadow, -9.0, 0.0), (1.0, 0.0));
    assert_eq!(covers(&shadow, 16.0, 3.0), (0.0, 0.0));
  }

  #[test]
  fn a_shadows_blur_softens_it_as_a_feather_does() {
    let glow = shadowed(Shape::new(ShapeNode::circle(10.0)), (0.0, 0.0), 4.0, 2.0);
    let soft = feathered(Shape::new(ShapeNode::circle(12.0)), 4.0);
    for x in [11.0, 12.0, 13.0, 13.9, 14.1] {
      assert!(
        (covers(&glow, x, 0.0).1 - covered(&soft, x, 0.0, 0.0)).abs() < 1e-5,
        "at {x}"
      );
    }
  }

  #[test]
  fn a_shadow_follows_the_shapes_edge_not_its_strokes() {
    let ring = shadowed(ring(10.0, 2.0), (0.0, 0.0), 0.0, 1.0);
    assert_eq!(covers(&ring, 0.0, 0.0), (1.0, 1.0));
    assert_eq!(covers(&ring, 10.5, 0.0), (0.0, 1.0));
    assert_eq!(covers(&ring, 11.5, 0.0).1, 0.0);
  }

  #[test]
  fn a_shadow_can_be_animated() {
    let moves = Prop::Keyframes(Keyframes {
      keys: vec![Key::new(0.0, Vec2::ZERO, Curve::Linear)],
      cycle: Cycle::Once,
    });
    assert!(
      Shape::new(ShapeNode::circle(1.0))
        .adjust(ShapeAdjust::Shadow {
          offset: moves,
          blur: 0.0.into(),
          spread: 0.0.into(),
          color: Color(Rgba([0, 0, 0, 255])).into(),
        })
        .is_animated()
    );
  }

  #[test]
  fn a_feather_can_be_animated() {
    let grows = Prop::Keyframes(Keyframes {
      keys: vec![Key::new(0.0, 1.0, Curve::Linear)],
      cycle: Cycle::Once,
    });
    assert!(
      Shape::new(ShapeNode::circle(1.0))
        .adjust(ShapeAdjust::Feather { width: grows })
        .is_animated()
    );
  }

  fn diamond() -> Shape {
    Shape::new(ShapeNode::Diamond {
      width: 20.0.into(),
      height: 20.0.into(),
    })
  }

  fn shift(amount: f32, rotation: f32) -> Transform {
    Transform::Shift {
      amount: amount.into(),
      rotation: rotation.into(),
    }
  }

  #[test]
  fn a_diamond_is_widest_halfway_down() {
    let shape = diamond();
    for (x, y) in [(0.0, 0.0), (9.0, 0.0), (-9.0, 0.0), (0.0, 9.0), (0.0, -9.0)] {
      assert_eq!(covered(&shape, x, y, 0.1), 1.0, "at ({x}, {y})");
    }
    assert_eq!(covered(&shape, 6.0, 6.0, 0.1), 0.0);
    assert_eq!(covered(&shape, -6.0, -6.0, 0.1), 0.0);
  }

  #[test]
  fn a_shift_moves_a_diamonds_widest_point_up_and_down() {
    let shape = diamond().transform(shift(-0.5, 0.0));
    assert_eq!(covered(&shape, 9.0, -5.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 9.0, 0.0, 0.1), 0.0);
    assert_eq!(covered(&shape, 0.0, 9.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 0.0, -9.0, 0.1), 1.0);
  }

  #[test]
  fn a_shift_all_the_way_squashes_one_half_flat() {
    let shape = diamond().transform(shift(1.0, 0.0));
    // a triangle pointing up, its base along the bottom
    assert_eq!(covered(&shape, 9.0, 9.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 0.0, -9.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 6.0, -6.0, 0.1), 0.0);
  }

  #[test]
  fn a_shift_turns_with_its_rotation() {
    // at 90 degrees the line points left, so the corners at the top and bottom move that way
    let shape = diamond().transform(shift(0.5, 90.0));
    assert_eq!(covered(&shape, -5.0, 9.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 0.0, 9.0, 0.1), 0.0);
  }

  #[test]
  fn a_shift_bends_a_straight_side_where_it_crosses_the_middle() {
    // a square turned on its side is a diamond, and shifts as one
    let square = Shape::new(ShapeNode::Rect {
      width: 20.0.into(),
      height: 20.0.into(),
    });
    let shape = square
      .transform(Transform::Rotate(45.0.into()))
      .transform(shift(-0.5, 0.0));
    let reach = 10.0 * std::f32::consts::SQRT_2;
    assert_eq!(covered(&shape, reach - 1.0, -reach / 2.0, 0.1), 1.0);
    assert_eq!(covered(&shape, reach - 1.0, 0.0, 0.1), 0.0);
  }

  #[test]
  fn a_shift_moves_in_the_space_the_transforms_before_it_leave() {
    let shape = diamond()
      .transform(Transform::Translate(Vec2::new(100.0, 50.0).into()))
      .transform(shift(-0.5, 0.0));
    assert_eq!(covered(&shape, 109.0, 45.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 109.0, 50.0, 0.1), 0.0);
  }

  #[test]
  fn text_isnt_shifted_and_its_outline_is_its_box() {
    let variables = Variables::new();
    let text = Shape::new(ShapeNode::text("A", "nothing", 8.0, Vec2::new(20.0, 10.0)))
      .transform(shift(1.0, 0.0));
    let outline = text.pose(&env(0.0, &variables)).unwrap().outline;
    assert_eq!(outline.len(), 4);
  }

  #[test]
  fn a_bulge_curves_a_diamonds_sides() {
    assert_eq!(covered(&diamond(), 6.0, 6.0, 0.1), 0.0);
    assert_eq!(
      covered(
        &diamond().transform(Transform::Bulge(0.25.into())),
        6.0,
        6.0,
        0.1
      ),
      1.0
    );
    assert_eq!(
      covered(
        &diamond().transform(Transform::Bulge((-0.25).into())),
        3.0,
        3.0,
        0.1
      ),
      0.0
    );
  }

  #[test]
  fn a_round_turns_a_rects_corners_into_arcs() {
    let rect = Shape::new(ShapeNode::Rect {
      width: 20.0.into(),
      height: 20.0.into(),
    });
    let rounded = rect.clone().transform(Transform::Round(5.0.into()));
    assert_eq!(covered(&rect, 9.5, 9.5, 0.1), 1.0);
    assert_eq!(covered(&rounded, 9.5, 9.5, 0.1), 0.0);
    assert_eq!(covered(&rounded, 8.0, 8.0, 0.1), 1.0);
    assert_eq!(covered(&rounded, 9.5, 0.0, 0.1), 1.0);
  }

  #[test]
  fn a_round_is_in_the_space_the_transforms_before_it_leave() {
    let rect = Shape::new(ShapeNode::Rect {
      width: 2.0.into(),
      height: 2.0.into(),
    });
    // 5 across once scaled, around (5, 5)
    let shape = rect
      .transform(Transform::Round(0.5.into()))
      .transform(Transform::Scale(10.0.into()));
    assert_eq!(covered(&shape, 8.0, 8.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 9.0, 9.0, 0.1), 0.0);
  }

  #[test]
  fn a_circle_has_no_corners_to_round_or_sides_to_bulge() {
    let variables = Variables::new();
    let circle = Shape::new(ShapeNode::circle(10.0));
    let reshaped = circle
      .clone()
      .transform(Transform::Bulge(0.5.into()))
      .transform(Transform::Round(5.0.into()));
    assert_eq!(
      reshaped.pose(&env(0.0, &variables)).unwrap().outline,
      circle.pose(&env(0.0, &variables)).unwrap().outline
    );
  }

  fn star(legs: f32) -> Shape {
    Shape::new(ShapeNode::Star {
      radius: 20.0.into(),
      legs: legs.into(),
      leg_width: 0.4.into(),
    })
  }

  fn bulged_star(legs: f32, amount: f32) -> Shape {
    star(legs).transform(Transform::Bulge(amount.into()))
  }

  #[test]
  fn a_stars_first_leg_points_up_and_the_rest_go_around() {
    let shape = star(5.0);
    let at = |degrees: f32, length: f32| Vec2::from_angle((degrees - 90.0).to_radians()) * length;
    for leg in 0..5 {
      let tip = at(leg as f32 * 72.0, 18.0);
      assert_eq!(covered(&shape, tip.x, tip.y, 0.1), 1.0, "leg {leg}");
      let between = at(leg as f32 * 72.0 + 36.0, 18.0);
      assert_eq!(
        covered(&shape, between.x, between.y, 0.1),
        0.0,
        "after leg {leg}"
      );
    }
    assert_eq!(covered(&shape, 0.0, 0.0, 0.1), 1.0);
  }

  #[test]
  fn a_star_of_one_leg_is_a_triangle_on_the_origin() {
    let shape = star(1.0);
    assert_eq!(covered(&shape, 0.0, -10.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 3.5, -1.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 0.0, 5.0, 0.1), 0.0);
    assert_eq!(covered(&shape, 5.0, -1.0, 0.1), 0.0);
  }

  #[test]
  fn a_bulge_curves_a_stars_sides_out_and_in() {
    // either side of the middle of the one leg's right-hand side, which runs from the tip at (0, -20) to (4, 0)
    let out = Vec2::new(20.0, -4.0).normalize();
    let (beyond, within) = (
      Vec2::new(2.0, -10.0) + out * 2.0,
      Vec2::new(2.0, -10.0) - out,
    );
    assert_eq!(
      covered(&bulged_star(1.0, 0.0), beyond.x, beyond.y, 0.1),
      0.0
    );
    assert_eq!(
      covered(&bulged_star(1.0, 0.25), beyond.x, beyond.y, 0.1),
      1.0
    );
    assert_eq!(
      covered(&bulged_star(1.0, 0.0), within.x, within.y, 0.1),
      1.0
    );
    // any further in, and the two sides cross
    assert_eq!(
      covered(&bulged_star(1.0, -0.07), within.x, within.y, 0.1),
      0.0
    );
  }

  #[test]
  fn a_star_of_two_legs_meets_at_their_bases() {
    let shape = star(2.0);
    for (x, y) in [(3.5, 0.0), (-3.5, 0.0), (0.0, 19.0), (0.0, -19.0)] {
      assert_eq!(covered(&shape, x, y, 0.1), 1.0, "at ({x}, {y})");
    }
    assert_eq!(covered(&shape, 4.5, 0.0, 0.1), 0.0);
  }

  #[test]
  fn a_star_with_no_legs_draws_nothing() {
    let variables = Variables::new();
    assert_eq!(covered(&star(0.0), 0.0, 0.0, 0.5), 0.0);
    assert_eq!(
      star(0.0).pose(&env(0.0, &variables)).unwrap().outline,
      vec![]
    );
    assert_eq!(
      star(1e9).pose(&env(0.0, &variables)).unwrap().outline.len(),
      MAX_LEGS as usize * 2
    );
  }

  #[test]
  fn a_chevron_is_a_band_that_rises_to_a_point_with_straight_sides() {
    let chevron = |notch: f32| {
      Shape::new(ShapeNode::Chevron {
        width: 20.0.into(),
        height: 20.0.into(),
        notch: notch.into(),
      })
    };
    let shape = chevron(0.5);
    // under the point, down each straight side, and in its bottom corners
    for (x, y) in [
      (0.0, -5.0),
      (9.0, 2.0),
      (-9.0, 2.0),
      (9.5, 8.0),
      (-9.5, 8.0),
    ] {
      assert_eq!(covered(&shape, x, y, 0.1), 1.0, "at ({x}, {y})");
    }
    // in the cut, and beside the point
    for (x, y) in [(0.0, 5.0), (0.0, 9.0), (8.0, -8.0), (-8.0, -8.0)] {
      assert_eq!(covered(&shape, x, y, 0.1), 0.0, "at ({x}, {y})");
    }
    // with no rise it's a rect
    for (x, y) in [(9.0, -9.0), (0.0, 9.0)] {
      assert_eq!(covered(&chevron(0.0), x, y, 0.1), 1.0, "at ({x}, {y})");
    }
  }

  /// A circle of radius 2 moved to `at`, then `transform`
  fn dot(at: (f32, f32), transform: Transform) -> Shape {
    Shape::new(ShapeNode::circle(2.0))
      .transform(Transform::Translate(Vec2::from(at).into()))
      .transform(transform)
  }

  fn mirror(center: (f32, f32), rotation: f32) -> Transform {
    Transform::Mirror {
      center: Vec2::from(center).into(),
      rotation: rotation.into(),
    }
  }

  fn revolve(center: (f32, f32), angle: f32, count: f32) -> Transform {
    Transform::Revolve {
      center: Vec2::from(center).into(),
      angle: angle.into(),
      count: count.into(),
    }
  }

  fn bisect(center: (f32, f32), rotation: f32) -> Transform {
    Transform::Bisect {
      center: Vec2::from(center).into(),
      rotation: rotation.into(),
    }
  }

  #[test]
  fn a_mirror_draws_the_shape_and_its_reflection() {
    let shape = dot((10.0, 0.0), mirror((0.0, 0.0), 0.0));
    assert_eq!(covered(&shape, 10.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&shape, -10.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 0.0, 0.0, 0.1), 0.0);
    // at 90 degrees, the line runs across
    let turned = dot((0.0, 10.0), mirror((0.0, 0.0), 90.0));
    assert_eq!(covered(&turned, 0.0, -10.0, 0.1), 1.0);
    assert_eq!(covered(&turned, -10.0, 0.0, 0.1), 0.0);
    // the line goes through its center
    let moved = dot((10.0, 0.0), mirror((4.0, 0.0), 0.0));
    assert_eq!(covered(&moved, -2.0, 0.0, 0.1), 1.0);
  }

  #[test]
  fn a_revolve_spreads_its_copies_over_its_angle() {
    let shape = dot((10.0, 0.0), revolve((0.0, 0.0), 180.0, 3.0));
    let at = |degrees: f32| Vec2::from_angle(degrees.to_radians()) * 10.0;
    for degrees in [0.0, 60.0, 120.0] {
      assert_eq!(
        covered(&shape, at(degrees).x, at(degrees).y, 0.1),
        1.0,
        "at {degrees} degrees"
      );
    }
    for degrees in [30.0, 180.0, 240.0] {
      assert_eq!(
        covered(&shape, at(degrees).x, at(degrees).y, 0.1),
        0.0,
        "at {degrees} degrees"
      );
    }
  }

  #[test]
  fn a_revolve_of_none_draws_nothing() {
    let variables = Variables::new();
    let shape = dot((10.0, 0.0), revolve((0.0, 0.0), 360.0, 0.0));
    assert_eq!(covered(&shape, 10.0, 0.0, 0.1), 0.0);
    assert_eq!(
      shape.outline(&env(0.0, &variables)),
      Vec::<Vec<Vec2>>::new()
    );
  }

  #[test]
  fn a_bisect_keeps_one_side_of_its_line() {
    let shape = Shape::new(ShapeNode::circle(10.0)).transform(bisect((0.0, 0.0), 0.0));
    assert_eq!(covered(&shape, 5.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&shape, -5.0, 0.0, 0.1), 0.0);
    assert!((covered(&shape, 0.0, 0.0, 0.5) - 0.5).abs() < 1e-4);
    // at 90 degrees the bottom is kept, and the edge of the circle still bounds it
    let turned = Shape::new(ShapeNode::circle(10.0)).transform(bisect((0.0, 0.0), 90.0));
    assert_eq!(covered(&turned, 0.0, 5.0, 0.1), 1.0);
    assert_eq!(covered(&turned, 0.0, -5.0, 0.1), 0.0);
    assert_eq!(covered(&turned, 0.0, 11.0, 0.1), 0.0);
  }

  #[test]
  fn transforms_after_a_copy_or_cut_move_all_of_it() {
    let copies = dot((10.0, 0.0), revolve((0.0, 0.0), 360.0, 2.0))
      .transform(Transform::Translate(Vec2::new(100.0, 0.0).into()));
    assert_eq!(covered(&copies, 110.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&copies, 90.0, 0.0, 0.1), 1.0);

    let cut = Shape::new(ShapeNode::circle(10.0))
      .transform(bisect((0.0, 0.0), 0.0))
      .transform(Transform::Scale(2.0.into()));
    assert_eq!(covered(&cut, 15.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&cut, -15.0, 0.0, 0.1), 0.0);
    // still in scene units across the cut, however it's scaled
    assert!((covered(&cut, 0.25, 0.0, 0.5) - 0.75).abs() < 1e-4);
  }

  #[test]
  fn a_bisect_after_a_revolve_cuts_every_copy() {
    let shape =
      dot((10.0, 0.0), revolve((0.0, 0.0), 360.0, 2.0)).transform(bisect((10.0, 0.0), 0.0));
    assert_eq!(covered(&shape, 11.0, 0.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 9.0, 0.0, 0.1), 0.0);
    assert_eq!(covered(&shape, -10.0, 0.0, 0.1), 0.0);
  }

  #[test]
  fn a_rotate_after_a_revolve_turns_around_its_center() {
    let shape =
      dot((10.0, 0.0), revolve((0.0, 0.0), 360.0, 2.0)).transform(Transform::Rotate(90.0.into()));
    assert_eq!(covered(&shape, 0.0, 10.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 0.0, -10.0, 0.1), 1.0);
    assert_eq!(covered(&shape, 10.0, 0.0, 0.1), 0.0);
  }

  #[test]
  fn a_pose_has_where_each_transform_turns_around() {
    let variables = Variables::new();
    let pose = dot((10.0, 5.0), mirror((0.0, 0.0), 0.0))
      .pose(&env(0.0, &variables))
      .unwrap();
    // into the translate, into the mirror, then on its line
    let expected = [Vec2::ZERO, Vec2::new(10.0, 5.0), Vec2::new(0.0, 5.0)];
    assert_eq!(pose.pivots.len(), expected.len());
    assert!(
      pose
        .pivots
        .iter()
        .zip(expected)
        .all(|(pivot, expected)| pivot.abs_diff_eq(expected, 1e-4)),
      "{:?}",
      pose.pivots
    );
    assert_eq!(pose.transforms[1], Affine2::IDENTITY);
    assert_eq!(pose.centers, vec![None, Some(Vec2::ZERO)]);
    assert!(
      pose.outline.iter().all(|point| point.x > 0.0),
      "the shape itself, without its reflection"
    );
  }

  #[test]
  fn a_pose_has_the_point_each_scale_keeps_still() {
    let variables = Variables::new();
    let scaling = crate::scene::Scaling {
      amount: 2.0.into(),
      anchor: Vec2::new(-1.0, -2.0).into(),
    };
    let shape = Shape::new(ShapeNode::circle(1.0))
      .transform(Transform::Translate(Vec2::new(10.0, 5.0).into()))
      .transform(Transform::Scale(scaling));
    let pose = shape.pose(&env(0.0, &variables)).unwrap();
    // from the center the translate moved it to
    assert_eq!(pose.anchors, vec![None, Some(Vec2::new(9.0, 3.0))]);
    assert!(
      pose.transforms[1]
        .transform_point2(Vec2::new(9.0, 3.0))
        .abs_diff_eq(Vec2::new(9.0, 3.0), 1e-4)
    );
  }

  #[test]
  fn a_pose_has_the_point_each_rotate_turns_around() {
    let variables = Variables::new();
    let rotation = crate::scene::Rotation {
      degrees: 90.0.into(),
      anchor: Vec2::new(-1.0, -2.0).into(),
    };
    let shape = Shape::new(ShapeNode::circle(1.0))
      .transform(Transform::Translate(Vec2::new(10.0, 5.0).into()))
      .transform(Transform::Rotate(rotation));
    let pose = shape.pose(&env(0.0, &variables)).unwrap();
    assert_eq!(pose.anchors, vec![None, Some(Vec2::new(9.0, 3.0))]);
    assert!(
      pose.transforms[1]
        .transform_point2(Vec2::new(9.0, 3.0))
        .abs_diff_eq(Vec2::new(9.0, 3.0), 1e-4)
    );
  }

  #[test]
  fn a_sample_takes_the_local_position_of_the_copy_it_is_in() {
    let variables = Variables::new();
    let shape = dot((10.0, 0.0), revolve((0.0, 0.0), 360.0, 2.0))
      .prepare(&env(0.0, &variables))
      .unwrap();
    let local = shape
      .cover(&Sample::new(Vec2::new(-10.0, 1.0), 0.1))
      .unwrap()
      .local;
    assert!(local.abs_diff_eq(Vec2::new(0.0, -1.0), 1e-4));
  }

  #[test]
  fn an_outline_has_a_loop_for_each_copy_with_cuts_taken_off() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    assert_eq!(
      dot((10.0, 0.0), revolve((0.0, 0.0), 180.0, 3.0))
        .outline(&frame)
        .len(),
      3
    );
    let cut = Shape::new(ShapeNode::circle(10.0))
      .transform(bisect((0.0, 0.0), 0.0))
      .outline(&frame);
    assert_eq!(cut.len(), 1);
    assert!(cut[0].iter().all(|point| point.x >= -1e-4));
    assert!(
      cut[0]
        .iter()
        .any(|point| point.abs_diff_eq(Vec2::new(0.0, 10.0), 1e-3))
    );
  }

  fn polyline(points: &[(f32, f32)]) -> ShapeNode {
    ShapeNode::Polyline {
      points: points
        .iter()
        .map(|(x, y)| Vec2::new(*x, *y).into())
        .collect(),
    }
  }

  fn bezier(points: &[((f32, f32), (f32, f32))]) -> ShapeNode {
    let points = points.iter().map(|(point, handle)| BezierPoint {
      point: Vec2::from(*point).into(),
      handle: Vec2::from(*handle).into(),
    });
    ShapeNode::Bezier {
      points: points.collect(),
    }
  }

  #[test]
  fn a_polyline_goes_from_its_first_point_to_its_last_at_an_even_speed() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    let path = Shape::new(polyline(&[(0.0, 0.0), (30.0, 0.0), (30.0, 10.0)]));
    for (phase, x, y) in [
      (0.0, 0.0, 0.0),
      (0.5, 20.0, 0.0),
      (0.75, 30.0, 0.0),
      (1.0, 30.0, 10.0),
    ] {
      assert!(
        path.along(phase, &frame).abs_diff_eq(Vec2::new(x, y), 1e-4),
        "at {phase}"
      );
    }
  }

  #[test]
  fn a_polyline_of_one_point_stays_on_it_and_one_of_none_at_the_origin() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    assert_eq!(
      Shape::new(polyline(&[(3.0, 4.0)])).along(0.5, &frame),
      Vec2::new(3.0, 4.0)
    );
    assert_eq!(Shape::new(polyline(&[])).along(0.5, &frame), Vec2::ZERO);
  }

  #[test]
  fn a_line_has_no_inside_to_draw() {
    let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    assert_eq!(covered(&Shape::new(polyline(&square)), 5.0, 5.0, 0.5), 0.0);
    assert_eq!(covered(&Shape::new(polyline(&square)), 5.0, 0.0, 0.5), 0.0);
    let curve = bezier(&[((0.0, 0.0), (0.0, 10.0)), ((10.0, 0.0), (0.0, -10.0))]);
    assert_eq!(covered(&Shape::new(curve), 5.0, 5.0, 0.5), 0.0);
  }

  #[test]
  fn a_stroke_draws_a_line_along_it() {
    let line = stroked(
      polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]),
      2.0,
      StrokeAlign::Centered,
    );
    assert_eq!(banded(&line, 5.0, 0.0, 0.0), 1.0);
    assert_eq!(banded(&line, 5.0, 0.9, 0.0), 1.0);
    assert_eq!(banded(&line, 5.0, -1.1, 0.0), 0.0);
    assert_eq!(banded(&line, 10.0, 5.0, 0.0), 1.0);
    // it doesn't close back to its first point
    assert_eq!(banded(&line, 5.0, 5.0, 0.0), 0.0);
    // with round ends
    assert_eq!(banded(&line, -0.9, 0.0, 0.0), 1.0);
    assert_eq!(banded(&line, -0.8, -0.8, 0.0), 0.0);
    let curve = Shape::new(bezier(&[
      ((0.0, 0.0), (0.0, 0.0)),
      ((10.0, 0.0), (0.0, 0.0)),
    ]))
    .adjust(stroke(2.0, StrokeAlign::Centered));
    assert_eq!(banded(&curve, 5.0, 0.5, 0.0), 1.0);
    assert_eq!(banded(&curve, 5.0, 1.5, 0.0), 0.0);
  }

  #[test]
  fn a_spiral_winds_out_to_its_radius_with_its_turns_evenly_spaced() {
    let spiral = stroked(
      ShapeNode::Spiral {
        radius: 10.0.into(),
        turns: 2.0.into(),
        flare: 0.0.into(),
      },
      1.0,
      StrokeAlign::Centered,
    );
    // straight up from the middle, it crosses each turn, ending at its radius
    assert_eq!(banded(&spiral, 0.0, -10.0, 0.0), 1.0);
    assert_eq!(banded(&spiral, 0.0, -5.0, 0.0), 1.0);
    assert_eq!(banded(&spiral, 0.0, -7.5, 0.0), 0.0);
    assert_eq!(banded(&spiral, 0.0, -2.5, 0.0), 0.0);
    // and it ends there, rather than going on around
    assert_eq!(banded(&spiral, 10.0, 0.0, 0.0), 0.0);
  }

  #[test]
  fn a_flared_spirals_turns_each_spread_out_by_its_flare() {
    let spiral = stroked(
      ShapeNode::Spiral {
        radius: 10.0.into(),
        turns: 2.0.into(),
        flare: 1.0.into(),
      },
      0.5,
      StrokeAlign::Centered,
    );
    // the outer turn is twice as far from the inner one as that is from the middle
    assert_eq!(banded(&spiral, 0.0, -10.0 / 3.0, 0.0), 1.0);
    assert_eq!(banded(&spiral, 0.0, -5.0, 0.0), 0.0);
  }

  #[test]
  fn a_wave_crosses_its_box_its_number_of_runs_in_its_form() {
    let wave = |style| {
      stroked(
        ShapeNode::Wave {
          width: 10.0.into(),
          height: 4.0.into(),
          runs: 2.5.into(),
          style,
        },
        1.0,
        StrokeAlign::Centered,
      )
    };
    for style in [WaveStyle::Smooth, WaveStyle::Zigzag, WaveStyle::Square] {
      let wave = wave(style);
      // from the bottom left, up to the top in the middle, and back down at the right
      assert_eq!(banded(&wave, -5.0, 2.0, 0.0), 1.0, "{style:?}");
      assert_eq!(banded(&wave, 0.0, -2.0, 0.0), 1.0, "{style:?}");
      assert_eq!(banded(&wave, 5.0, 2.0, 0.0), 1.0, "{style:?}");
      assert_eq!(banded(&wave, 0.0, 2.0, 0.0), 0.0, "{style:?}");
    }
    // a square wave's runs are columns, the first up its left side and the last down its right, joined along the top
    let square = wave(WaveStyle::Square);
    assert_eq!(banded(&square, -5.0, 0.0, 0.0), 1.0);
    assert_eq!(banded(&square, 5.0, 0.0, 0.0), 1.0);
    assert_eq!(banded(&square, -2.5, 0.0, 0.0), 0.0);
    // with nothing leading into it or out of it along the bottom
    assert_eq!(banded(&square, -2.5, 2.0, 0.0), 0.0);
    // where a zigzag goes straight across
    assert_eq!(banded(&wave(WaveStyle::Zigzag), -2.5, 0.0, 0.0), 1.0);
    assert_eq!(banded(&wave(WaveStyle::Zigzag), -1.0, 2.0, 0.0), 0.0);
  }

  #[test]
  fn a_stroke_on_a_line_is_centered_on_it_however_it_is_aligned() {
    for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
      let line = stroked(polyline(&[(0.0, 0.0), (10.0, 0.0)]), 2.0, align);
      assert_eq!(banded(&line, 5.0, 0.9, 0.0), 1.0, "{align:?}");
      assert_eq!(banded(&line, 5.0, -0.9, 0.0), 1.0, "{align:?}");
      assert_eq!(banded(&line, 5.0, 1.1, 0.0), 0.0, "{align:?}");
    }
  }

  #[test]
  fn a_stroke_on_a_line_is_in_scene_units_however_the_line_is_scaled() {
    let line = stroked(
      polyline(&[(0.0, 0.0), (1.0, 0.0)]),
      2.0,
      StrokeAlign::Centered,
    )
    .transform(Transform::Scale(10.0.into()));
    assert_eq!(banded(&line, 0.0, 0.9, 0.0), 1.0);
    assert_eq!(banded(&line, 0.0, 1.1, 0.0), 0.0);
  }

  #[test]
  fn a_reshaped_line_is_stroked_along_its_new_course() {
    let line = Shape::new(polyline(&[(-10.0, 0.0), (0.0, -10.0), (10.0, 0.0)]))
      .transform(Transform::Round(5.0.into()))
      .adjust(stroke(1.0, StrokeAlign::Centered));
    // the corner it rounded off is left bare
    assert_eq!(banded(&line, 0.0, -10.0, 0.0), 0.0);
    assert_eq!(banded(&line, -10.0, 0.0, 0.0), 1.0);
  }

  #[test]
  fn a_lines_shadow_is_the_line_grown_by_its_spread() {
    let line = || Shape::new(polyline(&[(0.0, 0.0), (10.0, 0.0)]));
    assert_eq!(
      covers(&shadowed(line(), (0.0, 0.0), 0.0, 1.0), 5.0, 0.9),
      (0.0, 1.0)
    );
    assert_eq!(
      covers(&shadowed(line(), (0.0, 0.0), 0.0, 1.0), 5.0, 1.1),
      (0.0, 0.0)
    );
    assert_eq!(
      covers(&shadowed(line(), (0.0, 0.0), 0.0, 0.0), 5.0, 0.0),
      (0.0, 0.0)
    );
  }

  #[test]
  fn a_line_does_not_close() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    let pose = Shape::new(polyline(&[(0.0, 0.0), (30.0, 0.0), (30.0, 10.0)]))
      .pose(&frame)
      .unwrap();
    assert_eq!(pose.outline.len(), 3);
    assert_eq!(pose.points, pose.outline);
    assert_eq!(pose.bounds, Bounds::new(Vec2::ZERO, Vec2::new(30.0, 10.0)));
    assert_eq!(pose.handles, vec![]);
  }

  #[test]
  fn a_bezier_with_no_handles_is_a_polyline() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    let path = Shape::new(bezier(&[
      ((0.0, 0.0), (0.0, 0.0)),
      ((30.0, 0.0), (0.0, 0.0)),
      ((30.0, 10.0), (0.0, 0.0)),
    ]));
    assert!(
      path
        .along(0.5, &frame)
        .abs_diff_eq(Vec2::new(20.0, 0.0), 1e-3)
    );
  }

  #[test]
  fn a_bezier_goes_through_its_points_and_leans_toward_its_handles() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    let path = Shape::new(bezier(&[
      ((0.0, 0.0), (0.0, 12.0)),
      ((20.0, 0.0), (0.0, -12.0)),
    ]));
    assert_eq!(path.along(0.0, &frame), Vec2::ZERO);
    assert!(
      path
        .along(1.0, &frame)
        .abs_diff_eq(Vec2::new(20.0, 0.0), 1e-4)
    );
    // the same arch both ways, and 3/4 of the way out to the handles at its top
    assert!(
      path
        .along(0.5, &frame)
        .abs_diff_eq(Vec2::new(10.0, 9.0), 1e-2)
    );
  }

  #[test]
  fn a_handle_stays_with_its_point_and_arrives_from_the_opposite_way() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    let path = ShapeNode::Bezier {
      points: vec![
        BezierPoint {
          point: Vec2::ZERO.into(),
          handle: Vec2::ZERO.into(),
        },
        BezierPoint {
          point: Vec2::new(10.0, 0.0).into(),
          handle: Vec2::new(0.0, 5.0).into(),
        },
        BezierPoint {
          point: Vec2::new(20.0, 0.0).into(),
          handle: Vec2::ZERO.into(),
        },
      ],
    };
    let line = path.outline(&frame);
    let middle = line[BEZIER_STEPS];
    assert_eq!(middle, Vec2::new(10.0, 0.0));
    let (before, after) = (
      line[BEZIER_STEPS - 1] - middle,
      line[BEZIER_STEPS + 1] - middle,
    );
    assert!(
      before.normalize().dot(after.normalize()) < -0.999,
      "turns a corner at the point"
    );
    assert!(after.y > 0.0 && before.y < 0.0);
  }

  #[test]
  fn a_beziers_middle_is_that_of_its_points() {
    let variables = Variables::new();
    let frame = env(0.0, &variables);
    let pose = Shape::new(bezier(&[
      ((0.0, 0.0), (0.0, 100.0)),
      ((20.0, 10.0), (0.0, -100.0)),
    ]))
    .pose(&frame)
    .unwrap();
    assert_eq!(pose.bounds, Bounds::new(Vec2::ZERO, Vec2::new(20.0, 10.0)));
    assert_eq!(pose.points, vec![Vec2::ZERO, Vec2::new(20.0, 10.0)]);
    assert_eq!(
      pose.handles,
      vec![Vec2::new(0.0, 100.0), Vec2::new(0.0, -100.0)]
    );
    assert_eq!(pose.outline.len(), 1 + BEZIER_STEPS);
  }

  #[test]
  fn a_bezier_is_animated_by_a_point_or_a_handle() {
    let moves = || {
      Prop::Keyframes(Keyframes {
        keys: vec![Key::new(0.0, Vec2::ZERO, Curve::Linear)],
        cycle: Cycle::Once,
      })
    };
    let by_point = BezierPoint {
      point: moves(),
      handle: Vec2::ZERO.into(),
    };
    let by_handle = BezierPoint {
      point: Vec2::ZERO.into(),
      handle: moves(),
    };
    assert!(
      ShapeNode::Bezier {
        points: vec![by_point]
      }
      .is_animated()
    );
    assert!(
      ShapeNode::Bezier {
        points: vec![by_handle]
      }
      .is_animated()
    );
    assert!(!bezier(&[((0.0, 0.0), (1.0, 1.0))]).is_animated());
  }

  #[test]
  fn a_rect_is_its_width_and_height_around_the_origin() {
    let rect = Shape::new(ShapeNode::Rect {
      width: 10.0.into(),
      height: 4.0.into(),
    });
    assert_eq!(covered(&rect, 0.0, 0.0, 0.5), 1.0);
    assert_eq!(covered(&rect, -4.0, 1.5, 0.5), 1.0);
    assert_eq!(covered(&rect, 0.0, 3.0, 0.5), 0.0);
    assert!((covered(&rect, 5.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((covered(&rect, 0.0, -2.0, 0.5) - 0.5).abs() < 1e-5);
  }

  #[test]
  fn a_rect_edge_is_in_scene_units_when_scaled() {
    let rect = Shape::new(ShapeNode::Rect {
      width: 1.0.into(),
      height: 0.2.into(),
    })
    .transform(Transform::Scale(20.0.into()));
    assert!((covered(&rect, 10.0, 0.0, 0.5) - 0.5).abs() < 1e-5);
    assert!((covered(&rect, 10.25, 0.0, 0.5) - 0.25).abs() < 1e-5);
    assert!((covered(&rect, 0.0, 2.25, 0.5) - 0.25).abs() < 1e-5);
  }

  #[test]
  fn a_rect_past_a_corner_is_measured_to_the_corner() {
    let rect = Shape::new(ShapeNode::Rect {
      width: 2.0.into(),
      height: 2.0.into(),
    });
    assert_eq!(covered(&rect, 1.3, 1.4, 0.2), 0.0);
    assert!(covered(&rect, 1.05, 1.05, 0.2) > 0.0);
  }

  #[test]
  fn a_rect_with_no_width_draws_nothing() {
    let rect = Shape::new(ShapeNode::Rect {
      width: 0.0.into(),
      height: 4.0.into(),
    });
    assert_eq!(covered(&rect, 0.0, 0.0, 0.5), 0.0);
  }

  #[test]
  fn sizes_change_over_time() {
    let variables = Variables::new();
    let grows = Prop::Keyframes(Keyframes {
      keys: vec![
        Key::new(0.0, 2.0, Curve::Linear),
        Key::new(1.0, 6.0, Curve::Linear),
      ],
      cycle: Cycle::Once,
    });
    let rect = Shape::new(ShapeNode::Rect {
      width: grows,
      height: 4.0.into(),
    });
    assert!(rect.is_animated());
    assert_eq!(
      rect.base.bounds(&env(0.5, &variables)),
      Bounds::new(Vec2::new(-2.0, -2.0), Vec2::new(2.0, 2.0))
    );
  }

  #[test]
  fn a_pose_has_what_an_editor_needs_to_work_out_a_drag() {
    let variables = Variables::new();
    let triangle = ShapeNode::Polygon {
      points: vec![
        Vec2::new(0.0, 0.0).into(),
        Vec2::new(4.0, 0.0).into(),
        Vec2::new(0.0, 2.0).into(),
      ],
    };
    let shape = Shape::new(triangle).transform(Transform::Translate(Vec2::new(1.0, 2.0).into()));
    let pose = shape.pose(&env(0.0, &variables)).unwrap();
    assert_eq!(
      pose.transforms,
      vec![Affine2::from_translation(Vec2::new(1.0, 2.0))]
    );
    assert_eq!(pose.bounds, Bounds::new(Vec2::ZERO, Vec2::new(4.0, 2.0)));
    assert_eq!(pose.points.len(), 3);
  }

  #[test]
  fn a_pose_turns_around_the_shape_where_it_has_been_moved() {
    let variables = Variables::new();
    let shape = Shape::new(ShapeNode::circle(1.0))
      .transform(Transform::Translate(Vec2::new(10.0, 0.0).into()))
      .transform(Transform::Rotate(90.0.into()));
    let pose = shape.pose(&env(0.0, &variables)).unwrap();
    assert!(
      pose.transforms[1]
        .transform_point2(Vec2::new(10.0, 0.0))
        .abs_diff_eq(Vec2::new(10.0, 0.0), 1e-5)
    );
  }

  #[test]
  fn a_collapsed_shape_has_no_pose() {
    let variables = Variables::new();
    let flat = Shape::new(ShapeNode::circle(1.0)).transform(Transform::Scale(0.0.into()));
    assert_eq!(flat.pose(&env(0.0, &variables)), None);
  }

  #[test]
  fn zero_radius_is_a_hard_edge() {
    let circle = Shape::new(ShapeNode::circle(0.5)).transform(Transform::Scale(10.0.into()));
    assert_eq!(covered(&circle, 4.99, 0.0, 0.0), 1.0);
    assert_eq!(covered(&circle, 5.01, 0.0, 0.0), 0.0);
  }
}
