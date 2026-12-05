use serde::{Deserialize, Serialize};

use crate::scene::layer::env;
use crate::scene::sweep::only_for_positions;
use crate::scene::{
  Animatable, EnvelopeSource, Env, ExternalEnvelope, Inputs, Keyframes, LayerFrame, Modulated, Random, Sweep,
  Value, VisitResponse,
};

/// A value in a definition that can be fixed, read from a variable, keyframed, picked at random, moved in a wave, swept
/// along a path, set off by a traversal's visits, or made to follow something outside the graphics
///
/// In RON: `Fixed(4.0)`, `Variable("size")`, `Keyframes((keys: [...]))`, `Random((picks: [...], spread: Float(0.0, 1.0)))`,
/// `Modulated((modulator: "pulse", spread: Float(0.0, 1.0)))`, `Sweep((layer: "orbit", position: Variable("lap")))`,
/// `Visit((traversal: "bolt", from: 0.0, to: 1.0, smooth_out: 3.0))`, or
/// `ExternalEnvelope((source: Sound(layer: "hits"), spread: Float(0.0, 1.0), release: 0.15))`. Files from before variables were named so can
/// say `Param` for `Variable`.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "T: Animatable + Deserialize<'de>"))]
pub enum Prop<T> {
  Fixed(T),
  /// Read from a variable, which is a value or points at one of the scene's named values. A missing variable, or one of
  /// the wrong type, gives the type's default.
  #[serde(alias = "Param")]
  Variable(String),
  /// Keyframes over time
  Keyframes(Keyframes<T>),
  /// Picked at random at set times
  Random(Random),
  /// Moves through a range by one of the scene's modulators, a repeating wave timed to the scene cycle
  Modulated(Modulated),
  /// Moves along another layer's region. Only valid for positions (`Vec2`); a file using it for anything else fails to load.
  #[serde(deserialize_with = "only_for_positions::<T, _>")]
  Sweep(Sweep),
  /// Responds to a traversal visiting the node being drawn, on a layer with a graph
  Visit(VisitResponse<T>),
  /// Follows the rise and fall of something outside the graphics, as an envelope follower does, such as the loudness of
  /// one of the scene's sounds
  ExternalEnvelope(ExternalEnvelope),
}

impl<T> From<T> for Prop<T> {
  fn from(value: T) -> Self {
    Self::Fixed(value)
  }
}

impl<T> Prop<T> {
  /// Whether it changes along the scene's timeline as it plays, which needs the scene to have a timing. One following
  /// the music changes with the music rather than the timeline, so a scene without a timing can have it.
  pub fn is_animated(&self) -> bool {
    match self {
      Self::Fixed(_) | Self::Variable(_) => false,
      Self::Sweep(sweep) => sweep.is_animated(),
      Self::ExternalEnvelope(envelope) => matches!(envelope.source, EnvelopeSource::Sound { .. }),
      Self::Keyframes(_) | Self::Random(_) | Self::Modulated(_) | Self::Visit(_) => true,
    }
  }
}

impl<T: Animatable> Prop<T> {
  /// Its value in `frame`, for a value that isn't sampled at a point, such as a sound layer's volume. A `Sweep` or
  /// `Visit` has no point to go on, so it gives what it would at the frame's origin with nothing visited.
  pub fn at(&self, frame: &LayerFrame) -> T {
    self.resolve(&env(frame))
  }

  pub(crate) fn resolve(&self, env: &Env) -> T {
    match self {
      Self::Fixed(value) => value.clone(),
      Self::Variable(name) => match env.variable(name) {
        Some(Value::Named(value)) => env
          .named(value)
          .and_then(|(named, env)| Some(T::named_prop(named)?.resolve(&env)))
          .unwrap_or_default(),
        value => value.and_then(T::from_value).unwrap_or_default(),
      },
      Self::Keyframes(keyframes) => keyframes.resolve(env.time),
      Self::Random(random) => random.resolve(env),
      Self::Modulated(modulated) => modulated.resolve(env),
      Self::Sweep(sweep) => T::from_point(sweep.resolve(env)).unwrap_or_default(),
      Self::Visit(response) => response.resolve(env),
      Self::ExternalEnvelope(envelope) => envelope.resolve(env),
    }
  }

  /// Adds the variables it reads to `inputs`
  pub fn read_inputs(&self, inputs: &mut Inputs) {
    match self {
      Self::Fixed(_) | Self::Keyframes(_) | Self::Random(_) | Self::Visit(_) => {}
      Self::Variable(name) => inputs.variable(name, T::VARIABLE_TYPE),
      Self::Modulated(modulated) => modulated.phase.read_inputs(inputs),
      Self::Sweep(sweep) => sweep.read_inputs(inputs),
      Self::ExternalEnvelope(envelope) => inputs.envelope(envelope.key()),
    }
  }
}

impl Prop<f32> {
  /// Like `resolve`, for values that are truncated to a whole number where they're used (blade counts, frame numbers).
  /// For a `Random`, this makes each pick differ from the one before as a whole number, even from a range.
  pub(crate) fn resolve_truncated(&self, env: &Env) -> f32 {
    match self {
      Self::Random(random) => random.resolve_truncated(env),
      other => other.resolve(env),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::scene::value::tests::env;
  use crate::scene::{
    Assets, Bounds, Color, Value, Variables, no_modulators, no_regions, no_values,
  };

  #[test]
  fn fixed_resolves_to_its_value() {
    let variables = Variables::new();
    assert_eq!(Prop::Fixed(3.0).resolve(&env(5.0, &variables)), 3.0);
  }

  #[test]
  fn param_prefers_the_games_value_over_the_default() {
    let defaults = Variables::from([
      ("size".into(), Value::Float(1.0)),
      ("other".into(), Value::Float(9.0)),
    ]);
    let variables = Variables::from([("size".into(), Value::Float(2.0))]);
    let env = Env {
      time: 0.0,
      cycle: 0,
      timing: None,
      playback_seed: 0,
      variables: &variables,
      music: None,
      defaults: &defaults,
      values: no_values(),
      modulators: no_modulators(),
      regions: no_regions(),
      depth: 0,
      assets: Assets::none(),
      viewport: Bounds::sized(glam::Vec2::ONE),
      lap: None,
      visits: None,
      fill_frame: glam::Affine2::IDENTITY,
    };
    assert_eq!(Prop::<f32>::Variable("size".into()).resolve(&env), 2.0);
    assert_eq!(Prop::<f32>::Variable("other".into()).resolve(&env), 9.0);
  }

  #[test]
  fn param_that_is_missing_or_the_wrong_type_is_the_default() {
    let variables = Variables::from([("size".into(), Value::Color(Color::default()))]);
    assert_eq!(
      Prop::<f32>::Variable("size".into()).resolve(&env(0.0, &variables)),
      0.0
    );
    assert_eq!(
      Prop::<f32>::Variable("nope".into()).resolve(&env(0.0, &variables)),
      0.0
    );
  }
}
