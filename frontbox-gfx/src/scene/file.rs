//! Reading and writing scene files as RON
//!
//! Files are written with RON's `implicit_some` and `unwrap_variant_newtypes` extensions, so they only state what
//! they change and avoid double parentheses. Fields that aren't written take their default.
//!
//! The top-level type, `Scene`, is defined in `frontbox-scene`.

use std::fmt;

use ron::extensions::Extensions;
use ron::ser::PrettyConfig;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// The format version this build writes, and the newest it reads
pub const VERSION: u32 = 2;

/// Scene file extension, in lowercase
pub const EXTENSION: &str = "scene";

/// Parses a scene file without validating it. The scene type has a `check` to call on the result.
pub fn load<T: DeserializeOwned>(source: &str) -> Result<T, FormatError> {
  options().from_str(source).map_err(FormatError::Read)
}

/// Serializes a scene to RON text, with `\n` line endings on every platform, so a file saved on Windows is the same
/// as one saved anywhere else
pub fn save<T: Serialize>(scene: &T) -> Result<String, FormatError> {
  let config = PrettyConfig::new()
    .indentor("  ")
    .new_line("\n")
    .extensions(extensions());
  options()
    .to_string_pretty(scene, config)
    .map_err(FormatError::Write)
}

/// Errors if `version` is newer than this build can read
pub fn check_version(version: u32) -> Result<(), FormatError> {
  if version > VERSION {
    return Err(FormatError::Newer { version });
  }
  Ok(())
}

fn extensions() -> Extensions {
  Extensions::IMPLICIT_SOME | Extensions::UNWRAP_VARIANT_NEWTYPES
}

fn options() -> ron::Options {
  ron::Options::default().with_default_extension(extensions())
}

#[derive(Debug)]
pub enum FormatError {
  Read(ron::error::SpannedError),
  Write(ron::Error),
  /// The file was written by a newer version of the format
  Newer {
    version: u32,
  },
  /// Parsed, but failed validation
  Invalid(String),
}

impl fmt::Display for FormatError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Read(e) => write!(f, "couldn't read scene: {e}"),
      Self::Write(e) => write!(f, "couldn't write scene: {e}"),
      Self::Newer { version } => {
        write!(
          f,
          "scene is format version {version}, but this build reads up to {VERSION}"
        )
      }
      Self::Invalid(e) => write!(f, "{e}"),
    }
  }
}

impl std::error::Error for FormatError {}

#[cfg(test)]
mod tests {
  use glam::Vec2;
  use image::Rgba;

  use super::*;
  use crate::animation::{Curve, Cycle};
  use crate::layout::Line;
  use crate::scene::test_scene::{Composition, Scene};
  use crate::scene::*;

  fn load(source: &str) -> Result<Scene, FormatError> {
    let composition: Composition = super::load(source)?;
    composition
      .check()
      .map_err(|err| FormatError::Invalid(err.to_string()))?;
    Ok(Scene::with_composition(Surface::Area, composition))
  }

  fn save(scene: &Scene) -> Result<String, FormatError> {
    super::save(&scene.composition)
  }

  fn sample_grid(scene: &Scene) -> Vec<Rgba<u8>> {
    let variables = Variables::new();
    [0.0, 0.5, 1.0, 1.5]
      .into_iter()
      .flat_map(|time| {
        let frame = LayerFrame {
          time,
          playback_seed: 0,
          variables: &variables,
          music: None,
          assets: Assets::none(),
          size: Vec2::new(100.0, 50.0),
          surface: scene.surface,
          visits: None,
          timing: None,
          defaults: no_variables(),
          values: no_values(),
          modulators: no_modulators(),
          regions: no_regions(),
        };
        (0..20)
          .flat_map(|y| {
            (0..40).map(move |x| Sample::new(Vec2::new(x as f32 * 2.5, y as f32 * 2.5), 1.0))
          })
          .map(move |s| scene.sample(&s, &frame))
      })
      .collect()
  }

  /// Uses every type in a definition
  fn everything() -> Scene {
    let mut scene = Scene::new(
      Surface::Area,
      vec![
        Layer::new(Fill::new(FillNode::Solid(Prop::Variable(
          "background".into(),
        )))),
        Layer::new(
          Fill::new(FillNode::Gradient {
            stops: vec![
              Stop::new(0.0, Color(Rgba([255, 204, 0, 255]))),
              Stop::new(1.0, Color(Rgba([255, 51, 0, 128]))),
            ],
            style: GradientStyle::Radial,
          })
          .transform(Transform::Rotate(90.0.into()))
          .adjust(ColorAdjust::HueShift(Prop::Variable("hue".into())))
          .adjust(ColorAdjust::Opacity(0.75.into()))
          .adjust(ColorAdjust::Brightness(1.25.into()))
          .adjust(ColorAdjust::Contrast(1.5.into())),
        )
        .region(
          Shape::new(ShapeNode::circle(0.5))
            .transform(Transform::Scale(40.0.into()))
            .transform(Transform::Translate(Prop::Keyframes(Keyframes {
              keys: vec![
                Key::new(0.0, Vec2::new(30.0, 25.0), Curve::Linear),
                Key::new(1.0, Vec2::new(70.0, 25.0), Curve::EaseInOut),
              ],
              cycle: Cycle::Forever,
            }))),
        ),
        Layer::new(
          Fill::new(FillNode::Noise {
            style: NoiseStyle::Ridged,
            scale: 0.5.into(),
            octaves: 4,
            evolution: Prop::Variable("boil".into()),
            seed: 7,
            stops: vec![
              Stop::new(Prop::Variable("cut".into()), Color(Rgba([0, 0, 0, 0]))),
              Stop::new(1.0, Color(Rgba([0, 255, 255, 255]))),
            ],
          })
          .transform(Transform::Translate(Vec2::new(3.0, 0.0).into()))
          .transform(Transform::Warp {
            amount: 0.1.into(),
            scale: 0.4.into(),
            octaves: 2,
            evolution: Prop::Variable("boil".into()),
            seed: 3,
          }),
        )
        .region(Shape::new(ShapeNode::Rect {
          width: 60.0.into(),
          height: 15.0.into(),
        })),
        Layer::new(Fill::new(FillNode::Cells {
          style: CellStyle::Value,
          scale: 0.2.into(),
          jitter: Prop::Variable("jitter".into()),
          evolution: 0.5.into(),
          seed: 4,
          stops: vec![
            Stop::new(0.0, Color(Rgba([0, 0, 0, 255]))),
            Stop::new(1.0, Color(Rgba([255, 128, 0, 255]))),
          ],
        })),
        Layer::new(
          Fill::new(FillNode::Solid(Color(Rgba([0, 0, 255, 255])).into())).adjust(
            ColorAdjust::Opacity(Prop::Modulated(Modulated {
              modulator: "pulse".into(),
              spread: Spread::Float(0.5, 1.0),
              phase: Box::new(Prop::Variable("offset".into())),
            })),
          ),
        )
        .region(Shape::new(ShapeNode::Polygon {
          points: vec![
            Vec2::new(0.0, 0.0).into(),
            Vec2::new(20.0, 0.0).into(),
            Vec2::new(10.0, 15.0).into(),
          ],
        })),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([255, 0, 0, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::circle(3.0))
            .adjust(ShapeAdjust::Stroke {
              width: 1.0.into(),
              align: StrokeAlign::Outside,
              fill: Fill::new(FillNode::Gradient {
                style: GradientStyle::Conical,
                stops: vec![
                  Stop::new(0.0, Color(Rgba([0, 255, 255, 255]))),
                  Stop::new(1.0, Color(Rgba([255, 212, 0, 255]))),
                ],
              })
              .adjust(ColorAdjust::Opacity(0.5.into())),
            })
            .adjust(ShapeAdjust::Stroke {
              width: 0.25.into(),
              align: StrokeAlign::Centered,
              fill: Fill::new(FillNode::Solid(Color(Rgba([255, 255, 255, 255])).into())),
            })
            .adjust(ShapeAdjust::Feather {
              width: Prop::Variable("softness".into()),
            })
            .adjust(ShapeAdjust::Shadow {
              offset: Vec2::new(1.0, -1.0).into(),
              blur: 2.0.into(),
              spread: 0.5.into(),
              color: Color(Rgba([0, 0, 0, 128])).into(),
            }),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([255, 255, 0, 255])).into(),
        )))
        .hidden()
        .region(
          Shape::new(ShapeNode::Star {
            radius: 20.0.into(),
            legs: 1.0.into(),
            leg_width: 0.4.into(),
          })
          .transform(Transform::Bulge(0.1.into()))
          .transform(Transform::Revolve {
            center: Vec2::new(0.0, -20.0).into(),
            angle: 360.0.into(),
            count: 4.0.into(),
          })
          .transform(Transform::Translate(Vec2::new(50.0, 25.0).into())),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([0, 255, 255, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::Diamond {
            width: 10.0.into(),
            height: 20.0.into(),
          })
          .transform(Transform::Bulge((-0.1).into()))
          .transform(Transform::Round(1.0.into()))
          .transform(Transform::Shift {
            amount: (-0.4).into(),
            rotation: 0.0.into(),
          })
          .transform(Transform::Mirror {
            center: Vec2::new(8.0, 0.0).into(),
            rotation: 20.0.into(),
          })
          .transform(Transform::Translate(Vec2::new(30.0, 25.0).into()))
          .transform(Transform::Repeat(Vec2::new(40.0, 0.0).into())),
        ),
        Layer::new(
          Fill::new(FillNode::Solid(Color(Rgba([0, 128, 255, 255])).into()))
            .transform(Transform::Repeat(Vec2::new(0.25, 0.5).into()))
            .transform(Transform::Polar {})
            .transform(Transform::Prism {
              turn: 20.0.into(),
              faces: 4.0.into(),
            }),
        )
        .region(
          Shape::new(ShapeNode::Star {
            radius: 15.0.into(),
            legs: 5.0.into(),
            leg_width: 0.4.into(),
          })
          .transform(Transform::Bisect {
            center: Vec2::new(0.0, 2.0).into(),
            rotation: 45.0.into(),
          })
          .transform(Transform::Translate(Vec2::new(70.0, 25.0).into())),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([255, 255, 255, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::text(
            "BALL 1",
            "fonts/pixel.ttf",
            8.0,
            Vec2::new(30.0, 8.0),
          ))
          .transform(Transform::Translate(Vec2::new(19.0, 9.0).into())),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([128, 255, 0, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::Chevron {
            width: 20.0.into(),
            height: 10.0.into(),
            notch: 0.4.into(),
          })
          .transform(Transform::Translate(Vec2::new(50.0, 40.0).into())),
        ),
        // the paths the sweeps below follow, which aren't drawn
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([0, 0, 255, 255])).into(),
        )))
        .name("orbit")
        .visible(false)
        .region(
          Shape::new(ShapeNode::circle(15.0))
            .transform(Transform::Translate(Vec2::new(50.0, 25.0).into())),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([0, 0, 255, 255])).into(),
        )))
        .name("line")
        .region(Shape::new(ShapeNode::Polyline {
          points: vec![Vec2::ZERO.into(), Vec2::new(10.0, 0.0).into()],
        })),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([0, 0, 255, 255])).into(),
        )))
        .name("curve")
        .region(Shape::new(ShapeNode::Bezier {
          points: vec![
            BezierPoint {
              point: Vec2::ZERO.into(),
              handle: Vec2::new(0.0, 5.0).into(),
            },
            BezierPoint {
              point: Vec2::new(10.0, 0.0).into(),
              handle: Vec2::new(0.0, -5.0).into(),
            },
          ],
        })),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([0, 255, 0, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::circle(4.0)).transform(Transform::Translate(Prop::Sweep(
            Sweep::new(
              "orbit",
              Prop::Keyframes(Keyframes::new(
                vec![
                  Key::new(0.25, 0.0, Curve::Linear),
                  Key::new(1.0, 1.0, Curve::Linear),
                ],
                Cycle::Once,
              )),
            ),
          ))),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([0, 255, 255, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::circle(4.0)).transform(Transform::Translate(Prop::Sweep(
            Sweep::new("line", Prop::Variable("lap".into())).ends(SweepEnds::PingPong),
          ))),
        ),
        Layer::new(Fill::new(FillNode::Solid(
          Color(Rgba([255, 0, 255, 255])).into(),
        )))
        .region(
          Shape::new(ShapeNode::circle(4.0)).transform(Transform::Translate(Prop::Sweep(
            Sweep::new(
              "curve",
              Prop::Modulated(Modulated {
                modulator: "back and forth".into(),
                spread: Spread::Float(0.0, 1.0),
                phase: Box::new(0.0.into()),
              }),
            ),
          ))),
        ),
      ],
    );
    scene.variables.insert(
      "background".into(),
      Value::Color(Color(Rgba([16, 16, 16, 255]))),
    );
    scene.variables.insert("lap".into(), Value::Float(0.5));
    scene.modulators.insert(
      "pulse".into(),
      Modulator::new(
        Waveform::new(Curve::EaseIn.reverse()).decay(Curve::BounceOut),
        2.0,
      ),
    );
    scene.modulators.insert(
      "back and forth".into(),
      Modulator::new(
        Waveform::new(Curve::Linear).decay(Curve::Linear.reverse()),
        1.0,
      ),
    );
    scene.timing(Timing::new(1.0, Cycle::Forever))
  }

  #[test]
  fn a_sweep_only_loads_on_a_position() {
    let sweep = r#"Sweep(layer: "track", position: Fixed(0.5))"#;
    let scene = |transform: &str, radius: &str, color: &str| {
      format!(
        "(timing: (duration: 1.0), layers: [(
          name: \"track\",
          region: (base: Circle(radius: Fixed(5.0))),
          fill: (base: Solid(Fixed(0, 0, 255, 255))),
        ), (
          region: (transform: [{transform}], base: Ellipse(rx: Fixed(1.0), ry: {radius})),
          fill: (base: Solid({color})),
        )])"
      )
    };
    let (radius, color) = ("Fixed(1.0)", "Fixed(255, 0, 0, 255)");
    assert!(load(&scene(&format!("Translate({sweep})"), radius, color)).is_ok());

    let not_positions = [
      scene(&format!("Bulge({sweep})"), radius, color),
      scene("", sweep, color),
      scene("", radius, sweep),
    ];
    for source in not_positions {
      let error = load(&source).unwrap_err().to_string();
      assert!(error.contains("only a position"), "{error}");
    }
  }

  #[test]
  fn a_rotate_loads_with_an_anchor_or_only_its_degrees() {
    let rotate = |transform: &str| {
      let scene: Scene = load(&format!("(timing: (duration: 1.0), layers: [(fill: (transform: [{transform}], base: Solid(Fixed(255, 0, 0, 255))))])")).unwrap();
      let Some(Transform::Rotate(rotation)) = scene.layers[0].fill.transform.first().cloned()
      else {
        panic!("{scene:?}");
      };
      rotation
    };
    let only_degrees = rotate("Rotate(Fixed(90.0))");
    assert!(matches!(
      (only_degrees.degrees, only_degrees.anchor),
      (Prop::Fixed(90.0), Prop::Fixed(Vec2::ZERO))
    ));
    let anchored = rotate("Rotate(degrees: Fixed(90.0), anchor: Fixed((1.0, -1.0)))");
    assert!(matches!(anchored.anchor, Prop::Fixed(anchor) if anchor == Vec2::new(1.0, -1.0)));
    let written = super::save(&Transform::Rotate(Rotation::from(90.0))).unwrap();
    assert!(
      matches!(super::load::<Transform>(&written), Ok(Transform::Rotate(_))),
      "{written}"
    );
  }

  #[test]
  fn a_scale_loads_with_an_anchor_or_only_its_amount() {
    let scale = |transform: &str| {
      let scene: Scene = load(&format!("(timing: (duration: 1.0), layers: [(fill: (transform: [{transform}], base: Solid(Fixed(255, 0, 0, 255))))])")).unwrap();
      let Some(Transform::Scale(scaling)) = scene.layers[0].fill.transform.first().cloned() else {
        panic!("{scene:?}");
      };
      scaling
    };
    let only_amount = scale("Scale(Fixed(2.0))");
    assert!(matches!(
      (only_amount.amount, only_amount.anchor),
      (Prop::Fixed(2.0), Prop::Fixed(Vec2::ZERO))
    ));
    let anchored = scale("Scale(amount: Fixed(2.0), anchor: Fixed((1.0, -1.0)))");
    assert!(matches!(anchored.anchor, Prop::Fixed(anchor) if anchor == Vec2::new(1.0, -1.0)));
    let written = super::save(&Transform::Scale(Scaling::from(2.0))).unwrap();
    assert!(
      matches!(super::load::<Transform>(&written), Ok(Transform::Scale(_))),
      "{written}"
    );
  }

  #[test]
  fn a_random_from_before_force_unique_was_dropped_still_loads() {
    let source = "(timing: (duration: 1.0), layers: [(fill: (base: Solid(Random(
      picks: [(at: 0.0)],
      spread: Color(hue: (0.0, 360.0)),
      force_unique: false,
    ))))])";
    let written = save(&load(source).unwrap()).unwrap();
    assert!(!written.contains("force_unique"), "{written}");
  }

  #[test]
  fn random_props_read_and_write() {
    let source = "(timing: (duration: 2.0), layers: [(fill: (base: Solid(Random(
      picks: [(at: 0.0), (at: 1.0, smooth_in: 0.25, smooth_out: 0.5)],
      spread: Color(hue: (330.0, 390.0)),
      seed: 7,
    ))))])";
    let written = save(&load(source).unwrap()).unwrap();
    let loaded = load(&written).unwrap();
    let FillNode::Solid(Prop::Random(random)) = &loaded.layers[0].fill.base else {
      panic!("{written}");
    };
    assert_eq!(
      random.picks,
      [
        Pick::new(0.0),
        Pick {
          at: 1.0,
          smooth_in: 0.25,
          smooth_out: 0.5
        }
      ]
    );
    assert_eq!(
      random.spread,
      Spread::Color {
        hue: (330.0, 390.0)
      }
    );
    assert_eq!(random.seed, 7);
  }

  #[test]
  fn a_pool_reads_and_writes() {
    let source = "(timing: (duration: 2.0), layers: [(fill: (base: Solid(Random(
      picks: [(at: 0.0)],
      spread: Pool([Color(255, 0, 0, 255), Color(0, 0, 255, 255)]),
    ))))])";
    let written = save(&load(source).unwrap()).unwrap();
    let loaded = load(&written).unwrap();
    let FillNode::Solid(Prop::Random(random)) = &loaded.layers[0].fill.base else {
      panic!("{written}");
    };
    assert_eq!(
      random.spread,
      Spread::Pool(vec![
        Value::Color(Color(Rgba([255, 0, 0, 255]))),
        Value::Color(Color(Rgba([0, 0, 255, 255])))
      ])
    );
  }

  #[test]
  fn modulated_props_read_and_write() {
    let source = r#"(
      timing: (duration: 2.0),
      modulators: {"slow": (waveform: (attack: Reverse(EaseIn), decay: BounceOut), rate: 1.5)},
      layers: [(fill: (base: Solid(Modulated(
        modulator: "slow",
        spread: Color(hue: (0.0, 120.0)),
        phase: Keyframes(keys: [(at: 0.0, value: 0.0), (at: 2.0, value: 1.0)]),
      ))))],
    )"#;
    let written = save(&load(source).unwrap()).unwrap();
    let loaded = load(&written).unwrap();
    let FillNode::Solid(Prop::Modulated(modulated)) = &loaded.layers[0].fill.base else {
      panic!("{written}");
    };
    let spread = Spread::Color { hue: (0.0, 120.0) };
    assert_eq!(
      (modulated.modulator.as_str(), &modulated.spread),
      ("slow", &spread)
    );
    let waveform = Waveform::new(Curve::EaseIn.reverse()).decay(Curve::BounceOut);
    assert_eq!(loaded.modulators["slow"], Modulator::new(waveform, 1.5));
    let Prop::Keyframes(phase) = &*modulated.phase else {
      panic!("{written}");
    };
    assert_eq!(
      phase
        .keys
        .iter()
        .map(|key| (key.at, key.value))
        .collect::<Vec<_>>(),
      [(0.0, 0.0), (2.0, 1.0)]
    );
  }

  #[test]
  fn a_modulated_with_no_phase_starts_at_the_start_of_its_wave() {
    let scene = load(
      r#"(
      timing: (duration: 1.0),
      modulators: {"rise": (waveform: (attack: Linear), rate: 1.0)},
      layers: [(fill: (base: Solid(Modulated(
        modulator: "rise", spread: Color(hue: (0.0, 360.0)),
      ))))],
    )"#,
    );
    let scene = scene.unwrap();
    let FillNode::Solid(Prop::Modulated(modulated)) = &scene.layers[0].fill.base else {
      panic!("{scene:?}");
    };
    assert!(matches!(*modulated.phase, Prop::Fixed(0.0)));
    assert_eq!(
      scene.modulators["rise"].waveform,
      Waveform::new(Curve::Linear)
    );
    let written = save(&scene).unwrap();
    assert!(!written.contains("decay"), "{written}");
  }

  #[test]
  fn round_trip_samples_the_same() {
    let scene = everything();
    let written = save(&scene).unwrap();
    let read = load(&written).unwrap();
    assert_eq!(
      sample_grid(&read),
      sample_grid(&scene),
      "written as:\n{written}"
    );
    assert_eq!(save(&read).unwrap(), written);
  }

  #[test]
  fn reads_a_hand_written_file() {
    let mut scene = load(
      r#"(
        layers: [
          (fill: (base: Gradient(stops: [
            (at: Fixed(0.0), color: Fixed(255, 0, 0, 255)),
            (at: Fixed(1.0), color: Fixed(0, 0, 255, 255)),
          ]))),
        ],
      )"#,
    )
    .unwrap();
    scene.surface = Surface::Sequence;

    let variables = Variables::new();
    let line = Line::new(3);
    let frame = LayerFrame {
      time: 0.0,
      playback_seed: 0,
      variables: &variables,
      music: None,
      assets: Assets::none(),
      size: Vec2::new(100.0, 50.0),
      surface: scene.surface,
      visits: None,
      timing: None,
      defaults: no_variables(),
      values: no_values(),
      modulators: no_modulators(),
      regions: no_regions(),
    };
    let colors: Vec<_> = line.samples().map(|s| scene.sample(&s, &frame)).collect();
    assert_eq!(colors[0], Rgba([255, 0, 0, 255]));
    assert_eq!(colors[2], Rgba([0, 0, 255, 255]));
  }

  #[test]
  fn a_gradient_with_no_style_is_linear() {
    let scene = load("(layers: [(fill: (base: Gradient(stops: [])))])").unwrap();
    assert!(matches!(
      scene.layers[0].fill.base,
      FillNode::Gradient {
        style: GradientStyle::Linear,
        ..
      }
    ));
  }

  #[test]
  fn a_gradient_from_before_colors_only_mixed_in_rgb_still_reads() {
    let scene = load(
      "(layers: [(fill: (base: Gradient(stops: [
        (at: Fixed(0.0), color: Fixed(255, 0, 0, 255)),
      ], space: Oklab, style: Radial)))])",
    )
    .unwrap();
    assert!(matches!(
      scene.layers[0].fill.base,
      FillNode::Gradient {
        style: GradientStyle::Radial,
        ..
      }
    ));
  }

  #[test]
  fn shapes_from_before_their_fields_were_renamed_still_read() {
    let scene = load(
      "(layers: [
        (fill: (base: Solid(Fixed(255, 0, 0, 255))), shape: (base: Ellipse(r1: Fixed(2.0), r2: Fixed(10.0)))),
        (fill: (base: Solid(Fixed(255, 0, 0, 255))), shape: (base: Route(points: []))),
      ])",
    )
    .unwrap();
    let base = |index: usize| &scene.layers[index].region.as_ref().unwrap().base;
    assert!(matches!(
      base(0),
      ShapeNode::Ellipse {
        rx: Prop::Fixed(10.0),
        ry: Prop::Fixed(2.0)
      }
    ));
    assert!(matches!(base(1), ShapeNode::Polyline { .. }));

    let written = save(&scene).unwrap();
    assert!(
      ["rx:", "Polyline("]
        .iter()
        .all(|name| written.contains(name)),
      "{written}"
    );
  }

  #[test]
  fn an_animated_image_keeps_its_frame_when_written_and_read() {
    let frame = Keyframes {
      keys: vec![
        Key::new(0.0, 0.0, Curve::Linear),
        Key::new(1.0, 2.0, Curve::Linear),
      ],
      cycle: Default::default(),
    };
    let image = FillNode::Image {
      name: "a.gif".into(),
      frame: Some(Prop::Keyframes(frame)),
      size: ImageSize::Stretch,
    };
    let scene = Scene::new(Surface::Area, vec![Layer::new(Fill::new(image))])
      .timing(Timing::new(1.0, Cycle::Once));
    let read = load(&save(&scene).unwrap()).unwrap();

    let first = Rgba([255, 0, 0, 255]);
    let last = Rgba([0, 0, 255, 255]);
    let art = [first, first, last].map(|color| image::RgbaImage::from_pixel(1, 1, color));
    let (mut assets, variables) = (Assets::new(), Variables::new());
    assets.insert_picture("a.gif", Picture::animated(art, 0.3));

    let size = Vec2::new(1.0, 1.0);
    let at = Sample::new(Vec2::splat(0.5), 0.1);
    let color = |scene: &Scene, time| {
      scene.sample(
        &at,
        &LayerFrame {
          time,
          playback_seed: 0,
          variables: &variables,
          music: None,
          assets: &assets,
          size,
          surface: scene.surface,
          visits: None,
          timing: None,
          defaults: no_variables(),
          values: no_values(),
          modulators: no_modulators(),
          regions: no_regions(),
        },
      )
    };
    for time in [0.0, 0.4, 1.0] {
      assert_eq!(color(&read, time), color(&scene, time));
    }
    assert_eq!(color(&read, 0.0), first);
    assert_eq!(color(&read, 1.0), last);
  }

  #[test]
  fn an_image_keeps_its_native_size_when_written_and_read() {
    let image = FillNode::Image {
      name: "forest.png".into(),
      frame: None,
      size: ImageSize::Native,
    };
    let scene = Scene::new(Surface::Area, vec![Layer::new(Fill::new(image))]);
    let written = save(&scene).unwrap();
    assert!(written.contains("size: Native"), "{written}");
    let read = load(&written).unwrap();

    let art = image::RgbaImage::from_fn(1, 4, |_, y| Rgba([y as u8, 0, 0, 255]));
    let (mut assets, variables) = (Assets::new(), Variables::new());
    assets.insert_picture("forest.png", Picture::new(art));
    let size = Vec2::new(1.0, 2.0);
    let frame = LayerFrame {
      time: 0.0,
      playback_seed: 0,
      variables: &variables,
      music: None,
      assets: &assets,
      size,
      surface: scene.surface,
      visits: None,
      timing: None,
      defaults: no_variables(),
      values: no_values(),
      modulators: no_modulators(),
      regions: no_regions(),
    };
    let at = Sample::new(Vec2::new(0.5, 0.5), 0.5);
    assert_eq!(read.sample(&at, &frame), scene.sample(&at, &frame));
    assert_eq!(read.sample(&at, &frame), Rgba([1, 0, 0, 255]));
  }

  #[test]
  fn an_image_is_written_and_read_by_its_name() {
    let scene = Scene::new(
      Surface::Area,
      vec![Layer::new(Fill::new(FillNode::image("dmd/title.png")))],
    );
    let written = save(&scene).unwrap();
    assert!(
      written.contains(r#"name: "dmd/title.png""#)
        && !written.contains("frame")
        && !written.contains("size"),
      "{written}"
    );

    let read = load(&written).unwrap();
    assert_eq!(read.image_names().collect::<Vec<_>>(), ["dmd/title.png"]);

    let art = image::RgbaImage::from_fn(2, 2, |x, _| {
      if x == 0 {
        Rgba([255, 0, 0, 255])
      } else {
        Rgba([0, 0, 255, 255])
      }
    });
    let (mut assets, variables) = (Assets::new(), Variables::new());
    assets.insert_picture("dmd/title.png", Picture::new(art));
    let size = Vec2::new(2.0, 2.0);
    let frame = LayerFrame {
      time: 0.0,
      playback_seed: 0,
      variables: &variables,
      music: None,
      assets: &assets,
      size,
      surface: scene.surface,
      visits: None,
      timing: None,
      defaults: no_variables(),
      values: no_values(),
      modulators: no_modulators(),
      regions: no_regions(),
    };
    let at = Sample::new(Vec2::new(1.5, 0.5), 0.5);
    assert_eq!(read.sample(&at, &frame), scene.sample(&at, &frame));
    assert_eq!(read.sample(&at, &frame), Rgba([0, 0, 255, 255]));
  }

  #[test]
  fn reads_a_timing() {
    let scene = load("(timing: (duration: 2.5, cycle: Times(3)), layers: [])").unwrap();
    assert_eq!(scene.timing, Some(Timing::new(2.5, Cycle::Times(3))));

    // playing once is the default
    let scene = load("(timing: (duration: 2.5), layers: [])").unwrap();
    assert_eq!(scene.timing, Some(Timing::new(2.5, Cycle::Once)));
  }

  #[test]
  fn a_static_scene_writes_no_timing() {
    let written = save(&Scene::new(Surface::Area, vec![])).unwrap();
    assert!(!written.contains("timing"), "{written}");
    assert_eq!(load(&written).unwrap().timing, None);
  }

  #[test]
  fn refuses_keyframes_with_no_timing() {
    let result = load(
      r#"(
        layers: [(fill: (base: Solid(Keyframes(keys: [(at: 0.0, value: (0, 0, 0, 255))]))))],
      )"#,
    );
    assert!(matches!(result, Err(FormatError::Invalid(_))), "{result:?}");
  }

  #[test]
  fn a_layer_keeps_its_name_and_only_writes_one_it_has() {
    let fill = || Fill::new(FillNode::Solid(Color(Rgba([255, 0, 0, 255])).into()));
    let scene = Scene::new(
      Surface::Area,
      vec![Layer::new(fill()).name("sky"), Layer::new(fill())],
    );

    let written = save(&scene).unwrap();
    assert_eq!(written.matches("name:").count(), 1, "{written}");
    let read = load(&written).unwrap();
    assert_eq!(read.layers[0].name.as_deref(), Some("sky"));
    assert_eq!(read.layers[1].name, None);
  }

  #[test]
  fn refuses_a_timing_with_no_length() {
    let result = load("(timing: (duration: 0.0), layers: [])");
    assert!(matches!(result, Err(FormatError::Invalid(_))), "{result:?}");
  }

  #[test]
  fn a_layer_is_only_hidden_if_it_says_so() {
    let scene = load("(layers: [(fill: (base: Gradient(stops: [])))])").unwrap();
    assert!(!scene.layers[0].hidden);
    assert!(!save(&scene).unwrap().contains("hidden"));
  }

  #[test]
  fn a_mask_survives_a_save() {
    let fill = || Fill::new(FillNode::Solid(Color(Rgba([0, 0, 0, 255])).into()));
    let scene = Scene::new(
      Surface::Area,
      vec![Layer::new(fill()), Layer::new(fill()).inverted_mask()],
    );
    let saved = save(&scene).unwrap();
    let read = load(&saved).unwrap();
    assert!(!read.layers[0].mask && !read.layers[0].invert);
    assert!(read.layers[1].mask && read.layers[1].invert);
    assert_eq!(sample_grid(&read), sample_grid(&scene));
  }

  /// A layer on a graph using every algorithm, with responses to two of them
  fn on_a_graph() -> Scene {
    let traversal =
      |name: &str, algorithm| Traversal::new(name, NodeRef::name("0"), algorithm, 4.0);
    let traversals = vec![
      traversal(
        "breadth",
        TraversalAlgorithm::BreadthFirst { wander: 0.0.into() },
      )
      .start(0.5),
      traversal("depth", TraversalAlgorithm::DepthFirst),
      traversal(
        "distance",
        TraversalAlgorithm::Dijkstra { wander: 0.5.into() },
      ),
      traversal(
        "path",
        TraversalAlgorithm::ShortestPath {
          to: NodeRef::name("8"),
          wander: 0.5.into(),
        },
      ),
      traversal(
        "fan",
        TraversalAlgorithm::FanOut {
          to: NodeRef::name("7"),
          angle: 90.0.into(),
          count: 2.0.into(),
          wander: 0.5.into(),
        },
      ),
      traversal(
        "growth",
        TraversalAlgorithm::Growth {
          to: NodeRef::name("6"),
          reach: 25.0.into(),
          density: 2.0.into(),
          branching: 0.5.into(),
          wander: 0.5.into(),
        },
      ),
      Traversal::new(
        "search",
        NodeRef::Nearest(Prop::Variable("hit".into())),
        TraversalAlgorithm::AStar {
          to: NodeRef::name("0"),
        },
        Prop::Variable("speed".into()),
      ),
      Traversal::new(
        "walk",
        NodeRef::name("0"),
        TraversalAlgorithm::RandomWalk,
        Speed::Duration(None),
      ),
    ];
    let shown = VisitResponse {
      smooth_in: 0.5,
      hold: 1.0,
      smooth_out: Some(3.0),
      curve_in: Curve::EaseOut,
      curve_out: Curve::EaseIn,
      ..VisitResponse::new("path", 0.0, 1.0)
    };
    let counted = VisitResponse {
      overlap: Overlap::Add,
      ..VisitResponse::new("walk", 0.0, 20.0)
    };
    let stops = vec![
      Stop::new(0.0, Color(Rgba([255, 220, 0, 255]))),
      Stop::new(1.0, Color(Rgba([255, 255, 255, 255]))),
    ];
    let fill = Fill::new(FillNode::Gradient {
      stops,
      style: GradientStyle::Linear,
    })
    .transform(Transform::Translate(Vec2::new(-0.5, 0.0).into()))
    .transform(Transform::Fit("path".into()))
    .adjust(ColorAdjust::Opacity(Prop::Visit(shown)))
    .adjust(ColorAdjust::HueShift(Prop::Visit(counted)));
    let layer = Layer::new(fill).graph(GraphMask::new(traversals));
    Scene::new(Surface::Area, vec![layer]).timing(Timing::new(4.0, Cycle::Forever))
  }

  /// Colors on a 3 by 3 graph of nodes "0" to "8", 20 apart, over a few moments
  fn sample_graph(scene: &Scene) -> Vec<Rgba<u8>> {
    let variables = Variables::from([
      ("hit".into(), Value::Vec2(Vec2::new(45.0, 45.0))),
      ("speed".into(), Value::Float(3.0)),
    ]);
    let samples: Vec<Sample> = (0..9)
      .map(|i| Sample::new(Vec2::new((i % 3) as f32 * 20.0, (i / 3) as f32 * 20.0), 1.0).at_node(i))
      .collect();
    let nodes = samples
      .iter()
      .enumerate()
      .map(|(i, sample)| GraphNode::new(i.to_string(), sample.pos))
      .collect();
    let graph = Graph::build(nodes);
    [0.0, 0.3, 0.8, 1.5, 2.6]
      .into_iter()
      .flat_map(|time| {
        let frame = LayerFrame {
          time,
          playback_seed: 3,
          variables: &variables,
          music: None,
          assets: Assets::none(),
          size: Vec2::new(100.0, 50.0),
          surface: scene.surface,
          visits: None,
          timing: None,
          defaults: no_variables(),
          values: no_values(),
          modulators: no_modulators(),
          regions: no_regions(),
        };
        let visits = scene.visits(&graph, &frame);
        samples
          .iter()
          .map(|sample| scene.sample_visited(sample, &frame, &visits))
          .collect::<Vec<_>>()
      })
      .collect()
  }

  #[test]
  fn a_graph_round_trip_samples_the_same() {
    let scene = on_a_graph();
    let written = save(&scene).unwrap();
    let read = load(&written).unwrap();
    let colors = sample_graph(&read);
    assert_eq!(colors, sample_graph(&scene), "written as:\n{written}");
    assert!(colors.iter().any(|color| color[3] > 0), "nothing was shown");
    assert_eq!(save(&read).unwrap(), written);
  }

  #[test]
  fn reads_a_hand_written_graph() {
    let scene = load(
      r#"(timing: (duration: 2.0), layers: [(
        fill: (base: Solid(Fixed(255, 0, 0, 255)), adjust: [Opacity(Visit(traversal: "bolt", from: 0.0, to: 1.0, smooth_out: 3.0))]),
        graph: (edges: (rule: RelativeNeighborhood, max_length: 3.0), traversals: [(name: "bolt", from: Name("0"), algorithm: ShortestPath(to: Nearest(Fixed(40.0, 40.0))), speed: Rate(Fixed(30.0)))]),
      )])"#,
    )
    .unwrap();
    let mask = scene.layers[0].graph.as_ref().unwrap();
    assert!(
      matches!(&mask.traversals[0].algorithm, TraversalAlgorithm::ShortestPath { wander: Prop::Fixed(wander), .. } if *wander == 0.0)
    );
    let ColorAdjust::Opacity(Prop::Visit(response)) = &scene.layers[0].fill.adjust[0] else {
      panic!("{scene:?}");
    };
    assert_eq!(
      (response.smooth_in, response.smooth_out, response.overlap),
      (0.0, Some(3.0), Overlap::Max)
    );
  }

  #[test]
  fn a_newer_file_is_refused() {
    assert!(matches!(
      check_version(VERSION + 1),
      Err(FormatError::Newer { .. })
    ));
    assert!(check_version(VERSION).is_ok());
  }
}
