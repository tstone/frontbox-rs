use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::animation::Cycle;
use crate::scene::sound;
use crate::scene::{Animatable, Env, SceneError, SoundBands, Spread, Timing};

/// A value that follows the rise and fall of something outside the scene's graphics, as an envelope follower does
///
/// What it follows is its [`EnvelopeSource`]: content analyzed ahead of time into a curve from 0 to 1, such as a sound's
/// loudness, and where on the scene's timeline that content plays. The curve is slewed, so it rises no faster than
/// `attack` and falls no faster than `release` allow, then moves the value through `spread` as a modulator's wave does.
///
/// Nothing runs while the scene plays. The slewed curve is worked out when the scene's assets load
/// ([`PreparedEnvelope`]), so any moment can be sampled on its own, seeking and stalls included.
///
/// In a scene file:
/// `ExternalEnvelope(source: Sound(layer: "hits"), spread: Float(0.0, 1.0), attack: 0.005, release: 0.15)`
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalEnvelope {
  pub source: EnvelopeSource,
  /// The range it moves through, from where the curve is at 0 to where it's at its peak. For a `Vec2` or a color, every
  /// part moves together.
  pub spread: Spread,
  /// Decibels the curve is turned up (or down, below 0) by before anything else, so a quiet band reaches the top of its
  /// spread. What's turned up past the peak stays at the peak.
  #[serde(default, skip_serializing_if = "is_zero")]
  #[cfg_attr(feature = "ts", ts(as = "Option<f32>", optional))]
  pub gain: f32,
  /// Seconds the curve takes to rise from 0 to its peak, at the fastest. 0 rises as fast as the content does.
  #[serde(default, skip_serializing_if = "is_zero")]
  #[cfg_attr(feature = "ts", ts(as = "Option<f32>", optional))]
  pub attack: f32,
  /// Seconds the curve takes to fall from its peak to 0, at the fastest. 0 falls as fast as the content does.
  #[serde(default, skip_serializing_if = "is_zero")]
  #[cfg_attr(feature = "ts", ts(as = "Option<f32>", optional))]
  pub release: f32,
  /// How high the curve has to be, from 0 to 1 of its peak, to come through as it is. Below it, the curve is pushed down
  /// by `ratio`, as a gate or expander does, so the quiet between hits is ignored. 0 lets everything through.
  #[serde(default, skip_serializing_if = "is_zero")]
  #[cfg_attr(feature = "ts", ts(as = "Option<f32>", optional))]
  pub threshold: f32,
  /// How steeply the curve falls below `threshold`: at 2, a value half the threshold comes through at a quarter of it,
  /// and at 4, at a sixteenth. 1 doesn't push it down at all. None is a gate, shutting everything below the threshold.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[cfg_attr(feature = "ts", ts(optional))]
  pub ratio: Option<f32>,
}

impl ExternalEnvelope {
  pub fn new(source: EnvelopeSource, spread: Spread) -> Self {
    Self {
      source,
      spread,
      gain: 0.0,
      attack: 0.0,
      release: 0.0,
      threshold: 0.0,
      ratio: None,
    }
  }

  /// Turns the curve up by `decibels` before it's gated and slewed
  pub fn gain(mut self, decibels: f32) -> Self {
    self.gain = decibels;
    self
  }

  /// Gates the curve below `threshold`, from 0 to 1 of its peak: shut, unless a `ratio` slopes it
  pub fn threshold(mut self, threshold: f32) -> Self {
    self.threshold = threshold;
    self
  }

  /// Slopes the gate at `threshold` rather than shutting it: the curve below it falls `ratio` times as steeply
  pub fn ratio(mut self, ratio: f32) -> Self {
    self.ratio = Some(ratio);
    self
  }

  /// How its curve is turned up, gated, and slewed
  pub fn dynamics(&self) -> Dynamics {
    Dynamics {
      gain: 10f32.powf(self.gain / 20.0),
      attack: self.attack,
      release: self.release,
      threshold: self.threshold,
      ratio: self.ratio.unwrap_or(f32::INFINITY),
    }
  }

  pub fn attack(mut self, seconds: f32) -> Self {
    self.attack = seconds;
    self
  }

  pub fn release(mut self, seconds: f32) -> Self {
    self.release = seconds;
    self
  }

  /// What it follows and how it's gated and slewed, which is what [`Assets`](crate::scene::Assets) prepares it by
  pub fn key(&self) -> EnvelopeKey {
    EnvelopeKey {
      source: self.source.clone(),
      dynamics: self.dynamics().bits(),
    }
  }

  /// The value at `env`. Without its [`PreparedEnvelope`] in the assets, it gives the type's default.
  pub(crate) fn resolve<T: Animatable>(&self, env: &Env) -> T {
    let height = match &self.source {
      // the music isn't known until it plays, so it's followed from what's heard rather than prepared with the scene
      EnvelopeSource::Music { analysis } => env
        .music
        .map_or(0.0, |music| music.envelope(*analysis, self.dynamics())),
      EnvelopeSource::Sound { .. } => match env.assets.envelope(&self.key()) {
        Some(prepared) => prepared.height(env),
        None => return T::default(),
      },
    };
    self.spread.sample([height; 3]).unwrap_or_default()
  }
}

/// What an [`ExternalEnvelope`] follows
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EnvelopeSource {
  /// The sound of the scene's sound layer named `layer`, analyzed by `analysis`, as the layer plays it: from its start in
  /// each cycle, skipping what it skips and cut off where it's cut off. Where cycles overlap, it follows whichever is
  /// higher, each slewed on its own.
  Sound {
    layer: String,
    #[serde(default, skip_serializing_if = "Analysis::is_rms")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Analysis>", optional))]
    analysis: Analysis,
  },
  /// The music playing, wherever it is, analyzed by `analysis` from the analysis file beside each track. Through a
  /// crossfade, each track heard is followed as loud as its fade has it, added together. Silent while no music plays,
  /// and for a track that hasn't been analyzed.
  Music {
    #[serde(default, skip_serializing_if = "Analysis::is_rms")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Analysis>", optional))]
    analysis: Analysis,
  },
}

impl EnvelopeSource {
  /// The sound layer named `layer`, analyzed for its loudness
  pub fn sound(layer: impl Into<String>) -> Self {
    Self::Sound {
      layer: layer.into(),
      analysis: Analysis::Rms,
    }
  }
}

/// How content is turned into a curve from 0 to 1
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(
  Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Analysis {
  /// Loudness: the root mean square of the whole sound over windows of 20 ms, every 5 ms, scaled so its loudest is 1
  #[default]
  Rms,
  /// The loudness of a range of the sound's frequencies, as [`Self::Rms`] takes it and scaled so its own loudest is 1:
  /// a preset named for what's heard in it, or a range of its own
  Band(Band),
}

impl Analysis {
  fn is_rms(&self) -> bool {
    *self == Self::Rms
  }
}

/// A range of a sound's frequencies that an [`Analysis`] follows the loudness of
///
/// It's taken from the sound's octaves ([`OCTAVES`](crate::scene::OCTAVES)): those whose middle is in its range, so its
/// edges are an octave's rather than exactly where it says. That's plenty for following a sound, and any range comes
/// from the one analysis of a sound.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Band {
  /// Kick drums, without the bass line: about 40 to 100 Hz
  Kick,
  /// Kick drums and bass lines together: about 40 to 250 Hz
  Bass,
  /// Body and warmth: about 100 to 400 Hz
  LowMid,
  /// Snares, voices, and most instruments: about 150 Hz to 2 kHz
  Snare,
  /// Attack, and the edge of voices: about 2 to 6 kHz
  Presence,
  /// Hi-hats, cymbals, and air: 6 kHz and up
  Hats,
  /// Any range, from `from` to `to` Hz
  Custom { from: u32, to: u32 },
}

impl Band {
  /// Every preset, in the order they're offered
  pub const PRESETS: [Self; 6] = [
    Self::Kick,
    Self::Bass,
    Self::LowMid,
    Self::Snare,
    Self::Presence,
    Self::Hats,
  ];

  /// Its range, from and to, in Hz
  pub fn range(&self) -> (f32, f32) {
    match *self {
      Self::Kick => (40.0, 100.0),
      Self::Bass => (40.0, 250.0),
      Self::LowMid => (100.0, 400.0),
      Self::Snare => (150.0, 2000.0),
      Self::Presence => (2000.0, 6000.0),
      Self::Hats => (6000.0, 22000.0),
      Self::Custom { from, to } => (from as f32, to as f32),
    }
  }

  /// Whether it's a range from somewhere above 0 to somewhere higher
  pub fn is_range(&self) -> bool {
    let (from, to) = self.range();
    from > 0.0 && to > from
  }
}

/// An [`ExternalEnvelope`]'s source and dynamics: what a scene's assets prepare it by, and what
/// [`Inputs::envelopes`](crate::scene::Inputs::envelopes) lists
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvelopeKey {
  pub source: EnvelopeSource,
  /// As bits ([`Dynamics::bits`]), so keys can be compared and hashed
  dynamics: [u32; 5],
}

impl EnvelopeKey {
  pub fn dynamics(&self) -> Dynamics {
    Dynamics::from_bits(self.dynamics)
  }

  /// Errors for an attack or release that isn't 0 or more seconds, a gain that isn't a number of decibels, a threshold
  /// that isn't from 0 to 1 or a ratio under 1, or a band that isn't a range of frequencies
  pub fn check(&self) -> Result<(), SceneError> {
    let sound = self.source.followed();
    if let Analysis::Band(band) = self.source.analysis()
      && !band.is_range()
    {
      return Err(SceneError::NoBand { sound });
    }
    let dynamics = self.dynamics();
    let seconds = |slew: f32| slew.is_finite() && slew >= 0.0;
    if !(seconds(dynamics.attack) && seconds(dynamics.release)) {
      return Err(SceneError::NegativeSlew { sound });
    }
    let gain = dynamics.gain.is_finite() && dynamics.gain > 0.0;
    if !(gain && (0.0..=1.0).contains(&dynamics.threshold) && dynamics.ratio >= 1.0) {
      return Err(SceneError::NoGate { sound });
    }
    Ok(())
  }
}

/// How an [`ExternalEnvelope`] shapes the curve it follows: turned up by `gain`, gated below `threshold` by `ratio`, then
/// slewed by `attack` and `release`, as a mixing desk's channel has its gain before its gate. Gating before the slew, as
/// a gate's own attack and release do, lets the release carry the value down to 0 once the content falls under the
/// threshold, rather than cutting its fall short there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dynamics {
  /// What the curve is multiplied by first, up to its peak at most: 1 leaves it as it is
  pub gain: f32,
  /// Seconds the curve takes to rise from 0 to its peak, at the fastest
  pub attack: f32,
  /// Seconds the curve takes to fall from its peak to 0, at the fastest
  pub release: f32,
  /// From 0 to 1 of the curve's peak: what's at or above it comes through as it is
  pub threshold: f32,
  /// How many times as steeply the curve falls below `threshold`: 1 for not at all, infinite for a gate
  pub ratio: f32,
}

impl Dynamics {
  /// Slewed by `attack` and `release`, with no gain or gate
  pub fn slew(attack: f32, release: f32) -> Self {
    Self {
      gain: 1.0,
      attack,
      release,
      threshold: 0.0,
      ratio: 1.0,
    }
  }

  /// `value`, from 0 to 1, as the gate lets it through: as it is at or above the threshold, and below it pushed down as
  /// `threshold × (value / threshold)^ratio`, which meets the curve as it is at the threshold
  pub fn gated(&self, value: f32) -> f32 {
    if value >= self.threshold || self.threshold <= 0.0 {
      return value;
    }
    self.threshold * (value / self.threshold).powf(self.ratio)
  }

  /// `value`, from 0 to 1, turned up by the gain, up to the peak at most, then gated
  pub fn level(&self, value: f32) -> f32 {
    self.gated((value * self.gain).min(1.0))
  }

  /// `content`'s values turned up and gated ([`Self::level`]), then slewed from 0 before the first
  pub(crate) fn shaped(&self, content: &EnvelopeContent) -> Vec<f32> {
    let (rise, fall) = (
      most_per_value(content.rate, self.attack),
      most_per_value(content.rate, self.release),
    );
    let mut at = 0.0f32;
    content
      .values
      .iter()
      .map(|value| {
        at = self.level(*value).clamp(at - fall, at + rise);
        at
      })
      .collect()
  }

  pub(crate) fn bits(&self) -> [u32; 5] {
    [self.gain, self.attack, self.release, self.threshold, self.ratio].map(f32::to_bits)
  }

  fn from_bits(bits: [u32; 5]) -> Self {
    let [gain, attack, release, threshold, ratio] = bits.map(f32::from_bits);
    Self {
      gain,
      attack,
      release,
      threshold,
      ratio,
    }
  }
}

impl EnvelopeSource {
  /// How what it follows is analyzed
  pub fn analysis(&self) -> Analysis {
    match self {
      Self::Sound { analysis, .. } | Self::Music { analysis } => *analysis,
    }
  }

  /// What it follows, for saying so: the sound layer's name, or `music`
  pub fn followed(&self) -> String {
    match self {
      Self::Sound { layer, .. } => layer.clone(),
      Self::Music { .. } => "music".into(),
    }
  }
}

/// Content analyzed into a curve, before any slew: values from 0 to 1, `rate` of them a second, from the start of the
/// content. From [`Self::analyze`].
#[derive(Clone, PartialEq)]
pub struct EnvelopeContent {
  rate: f32,
  values: Vec<f32>,
}

impl EnvelopeContent {
  /// `values` from the start of the content, `rate` of them a second. Each is clamped to 0 to 1.
  pub fn new(rate: f32, values: Vec<f32>) -> Self {
    Self {
      rate,
      values: values
        .into_iter()
        .map(|value| value.clamp(0.0, 1.0))
        .collect(),
    }
  }

  /// A sound file's contents analyzed by `analysis`, for an external envelope to follow. `name` is the file's, whose
  /// extension hints at its format. The error says why it couldn't be decoded. Decodes the whole sound, so don't call
  /// this mid-frame.
  pub fn analyze(name: &str, bytes: Vec<u8>, analysis: Analysis) -> Result<Self, String> {
    match analysis {
      // without the octaves, which take a while longer
      Analysis::Rms => {
        let decoded = Decoded::new(name, bytes, false)?;
        Ok(Self::rms(&decoded.power, decoded.rate))
      }
      Analysis::Band(band) => Ok(SoundBands::analyze(name, bytes)?.band(band)),
    }
  }

  /// [`Analysis::Rms`] of a sound, given the mean square of its channels at each frame, `sample_rate` frames a second
  pub(crate) fn rms(power: &[f32], sample_rate: u32) -> Self {
    let (rate, values) = rms_values(power, sample_rate);
    Self::new(rate, scaled_to_peak(values))
  }

  /// Values a second
  pub fn rate(&self) -> f32 {
    self.rate
  }

  pub fn values(&self) -> &[f32] {
    &self.values
  }
}

impl fmt::Debug for EnvelopeContent {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("EnvelopeContent")
      .field("rate", &self.rate)
      .field("values", &self.values.len())
      .finish()
  }
}

/// A sound decoded for analysis: each frame's power, and its samples as one channel when they're asked for
pub(crate) struct Decoded {
  /// The mean square of each frame's channels
  pub power: Vec<f32>,
  /// The mean of each frame's channels, or none when they weren't asked for
  pub mono: Vec<f32>,
  /// Frames a second
  pub rate: u32,
}

impl Decoded {
  /// The sound file in `bytes`, named `name`, with its samples as one channel if `mono`. The error says why it couldn't
  /// be decoded.
  pub(crate) fn new(name: &str, bytes: Vec<u8>, mono: bool) -> Result<Self, String> {
    let (mut power, mut samples) = (Vec::new(), Vec::new());
    let rate = sound::decode_frames(name, bytes, |frame| {
      power.push(sound::frame_power(frame));
      if mono {
        samples.push(frame.iter().sum::<f32>() / frame.len().max(1) as f32);
      }
    })?;
    Ok(Self {
      power,
      mono: samples,
      rate,
    })
  }
}

/// The root mean square of a sound over windows of [`RMS_WINDOW`], every [`RMS_HOP`], given the power of each of its
/// frames, `sample_rate` a second: how many values a second, and each value, unscaled
pub(crate) fn rms_values(power: &[f32], sample_rate: u32) -> (f32, Vec<f32>) {
  let frames_per_value = (sample_rate as f32 * RMS_HOP).round().max(1.0) as usize;
  let half_window = (sample_rate as f32 * RMS_WINDOW / 2.0).round().max(1.0) as usize;
  // running sums, so each window's mean is a subtraction
  let mut sums = Vec::with_capacity(power.len() + 1);
  sums.push(0.0f64);
  for frame in power {
    sums.push(sums.last().unwrap() + *frame as f64);
  }
  let values = (0..power.len().div_ceil(frames_per_value))
    .map(|index| {
      let center = index * frames_per_value;
      let (from, to) = (
        center.saturating_sub(half_window),
        (center + half_window).min(power.len()),
      );
      ((sums[to] - sums[from]) / (to - from) as f64).sqrt() as f32
    })
    .collect();
  (sample_rate as f32 / frames_per_value as f32, values)
}

/// `values` scaled so the highest is 1. All 0 stays so.
pub(crate) fn scaled_to_peak(mut values: Vec<f32>) -> Vec<f32> {
  let peak = values.iter().copied().fold(0.0, f32::max);
  if peak > 0.0 {
    values.iter_mut().for_each(|value| *value /= peak);
  }
  values
}

/// The most a slew of `seconds` from 0 to 1 lets a curve move from one value to the next, at `rate` values a second. A
/// slew that isn't more than 0, including one that fails [`EnvelopeKey::check`], is none.
fn most_per_value(rate: f32, seconds: f32) -> f32 {
  match seconds > 0.0 {
    true => 1.0 / (rate * seconds),
    false => f32::INFINITY,
  }
}

/// Seconds between [`Analysis::Rms`] values
const RMS_HOP: f32 = 0.005;

/// Seconds of sound each [`Analysis::Rms`] value is taken over: long enough to hold a whole wave of a low note, so a bass
/// doesn't flicker
const RMS_WINDOW: f32 = 0.02;

/// The most cycles an envelope follows at once, where a sound is longer than several cycles. The oldest are left out.
const MAX_OVERLAPS: u32 = 32;

/// An [`ExternalEnvelope`] ready to sample: its content slewed, and where that content plays in each cycle
///
/// Slewing depends on everything before, so it's done here, once, when the scene's assets load. Sampling is then a
/// lookup at any moment.
#[derive(Clone)]
pub struct PreparedEnvelope {
  rate: f32,
  /// Slewed, from the start of the content, then falling to 0 at the release's pace past its end
  values: Arc<[f32]>,
  release: f32,
  placement: Placement,
}

impl PreparedEnvelope {
  pub fn new(content: &EnvelopeContent, placement: Placement, dynamics: Dynamics) -> Self {
    let release = dynamics.release;
    let mut values = dynamics.shaped(content);
    let fall = most_per_value(content.rate, release);
    let mut at = values.last().copied().unwrap_or(0.0);
    while at > 0.0 {
      at = (at - fall).max(0.0);
      values.push(at);
    }
    Self {
      rate: content.rate,
      values: values.into(),
      release,
      placement,
    }
  }

  /// The slewed curve's height at `env`, 0 to 1: the highest of the plays of its content still going
  fn height(&self, env: &Env) -> f32 {
    let Some(timing) = env.timing else {
      return self.play(env.time - self.placement.start);
    };
    let now = env.cycle as f32 * timing.duration + env.time;
    self
      .plays(timing, now)
      .map(|start| self.play(now - start))
      .fold(0.0, f32::max)
  }

  /// When each play still going at `now` started, in seconds since the scene started
  fn plays(&self, timing: Timing, now: f32) -> impl Iterator<Item = f32> {
    let Placement { start, .. } = self.placement;
    let cycles = match timing.cycle {
      Cycle::Once => 1,
      Cycle::Times(times) => times,
      Cycle::Forever => u32::MAX,
    };
    let since_first = now - start;
    let last = (since_first / timing.duration)
      .floor()
      .min(cycles.saturating_sub(1) as f32);
    let first = ((since_first - self.length()) / timing.duration)
      .ceil()
      .max(0.0)
      .max(last - (MAX_OVERLAPS - 1) as f32);
    let plays = if last < first {
      0
    } else {
      (last - first) as u32 + 1
    };
    (0..plays).map(move |index| (first + index as f32) * timing.duration + start)
  }

  /// Seconds a play stays above 0 at most
  fn length(&self) -> f32 {
    let Placement { start, skip, end } = self.placement;
    let content = self.values.len() as f32 / self.rate - skip;
    end.map_or(content, |end| content.min(end - start + self.release))
  }

  /// The height `since` seconds into a play
  fn play(&self, since: f32) -> f32 {
    let Placement { start, skip, end } = self.placement;
    match end.map(|end| end - start) {
      Some(cut) if since >= cut => {
        let fallen = match self.release > 0.0 {
          true => (since - cut) / self.release,
          false => f32::INFINITY,
        };
        (self.at(cut + skip) - fallen).max(0.0)
      }
      _ if since < 0.0 => 0.0,
      _ => self.at(since + skip),
    }
  }

  /// The slewed curve `seconds` into the content, between its values
  fn at(&self, seconds: f32) -> f32 {
    let position = seconds * self.rate;
    let index = position.floor() as usize;
    let Some(&before) = self.values.get(index) else {
      return 0.0;
    };
    let after = self.values.get(index + 1).copied().unwrap_or(0.0);
    before + (after - before) * position.fract()
  }
}

impl fmt::Debug for PreparedEnvelope {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("PreparedEnvelope")
      .field("rate", &self.rate)
      .field("values", &self.values.len())
      .field("release", &self.release)
      .field("placement", &self.placement)
      .finish()
  }
}

/// Where content plays in each cycle of a scene, in seconds, as a scene's sound layer says: from `start` into the cycle,
/// `skip` seconds into the content, and cut off at `end` into the cycle if it has one
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
  pub start: f32,
  pub skip: f32,
  pub end: Option<f32>,
}

fn is_zero(seconds: &f32) -> bool {
  *seconds == 0.0
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::scene::value::tests::env;
  use crate::scene::{Assets, Prop, Variables, file};

  const AT_ONCE: Placement = Placement {
    start: 0.0,
    skip: 0.0,
    end: None,
  };

  /// Ten values a second, so each is a tenth of a second
  fn content(values: &[f32]) -> EnvelopeContent {
    EnvelopeContent::new(10.0, values.to_vec())
  }

  fn heights(prepared: &PreparedEnvelope, timing: Timing, times: &[f32]) -> Vec<f32> {
    let variables = Variables::new();
    times
      .iter()
      .map(|&time| {
        let env = Env {
          time: timing.local_time(time),
          cycle: timing.cycle_index(time),
          timing: Some(timing),
          ..env(0.0, &variables)
        };
        (prepared.height(&env) * 100.0).round() / 100.0
      })
      .collect()
  }

  fn forever(duration: f32) -> Timing {
    Timing::new(duration, Cycle::Forever)
  }

  #[test]
  fn without_slew_it_follows_the_content_between_its_values() {
    let prepared = PreparedEnvelope::new(&content(&[0.0, 1.0, 0.5]), AT_ONCE, Dynamics::slew(0.0, 0.0));
    assert_eq!(
      heights(&prepared, forever(10.0), &[0.0, 0.05, 0.1, 0.2, 0.3, 1.0]),
      [0.0, 0.5, 1.0, 0.5, 0.0, 0.0]
    );
  }

  #[test]
  fn attack_and_release_limit_how_fast_it_moves() {
    // rising 0.5 and falling 0.25 at most each tenth of a second
    let prepared = PreparedEnvelope::new(&content(&[1.0, 1.0, 1.0, 0.0]), AT_ONCE, Dynamics::slew(0.2, 0.4));
    assert_eq!(
      heights(
        &prepared,
        forever(10.0),
        &[0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7]
      ),
      [0.5, 1.0, 1.0, 0.75, 0.5, 0.25, 0.0, 0.0],
      "it releases past the end of its content"
    );
  }

  #[test]
  fn it_plays_from_the_layers_start_skipping_what_it_skips() {
    let placement = Placement {
      start: 0.5,
      skip: 0.1,
      end: None,
    };
    let prepared = PreparedEnvelope::new(&content(&[0.0, 1.0, 0.5]), placement, Dynamics::slew(0.0, 0.0));
    assert_eq!(
      heights(&prepared, forever(10.0), &[0.4, 0.5, 0.6, 0.7]),
      [0.0, 1.0, 0.5, 0.0]
    );
  }

  #[test]
  fn a_cut_off_falls_at_the_release_pace() {
    let held = content(&[1.0; 20]);
    let cut = Placement {
      end: Some(0.5),
      ..AT_ONCE
    };
    let released = PreparedEnvelope::new(&held, cut, Dynamics::slew(0.0, 0.4));
    assert_eq!(
      heights(&released, forever(10.0), &[0.4, 0.5, 0.7, 0.9, 1.0]),
      [1.0, 1.0, 0.5, 0.0, 0.0]
    );
    let sudden = PreparedEnvelope::new(&held, cut, Dynamics::slew(0.0, 0.0));
    assert_eq!(heights(&sudden, forever(10.0), &[0.4, 0.5]), [1.0, 0.0]);
  }

  #[test]
  fn each_cycle_plays_it_again() {
    let prepared = PreparedEnvelope::new(&content(&[1.0, 0.0]), AT_ONCE, Dynamics::slew(0.0, 0.0));
    assert_eq!(
      heights(&prepared, forever(1.0), &[0.0, 0.5, 1.0, 1.5, 7.0]),
      [1.0, 0.0, 1.0, 0.0, 1.0]
    );
    let twice = Timing::new(1.0, Cycle::Times(2));
    assert_eq!(
      heights(&prepared, twice, &[1.0, 2.0, 5.0]),
      [1.0, 0.0, 0.0],
      "no third cycle"
    );
  }

  #[test]
  fn where_cycles_overlap_it_follows_the_higher() {
    // half a second of sound, a cycle every fifth of a second: each new play starts low, under the last one's peak
    let swell = content(&[0.2, 0.6, 1.0, 1.0, 0.0]);
    let prepared = PreparedEnvelope::new(&swell, AT_ONCE, Dynamics::slew(0.0, 0.0));
    assert_eq!(
      heights(&prepared, forever(0.2), &[0.1, 0.2, 0.3]),
      [0.6, 1.0, 1.0]
    );
  }

  #[test]
  fn rms_is_loudness_scaled_so_the_loudest_is_one() {
    // a second at 1000 frames a second: silent, then loud, then half as loud
    let power: Vec<f32> = (0..1000)
      .map(|frame| match frame {
        0..300 => 0.0,
        300..600 => 0.16,
        _ => 0.04,
      })
      .collect();
    let analyzed = EnvelopeContent::rms(&power, 1000);
    assert_eq!(analyzed.rate(), 200.0);
    let at =
      |seconds: f32| (analyzed.values()[(seconds * 200.0) as usize] * 1000.0).round() / 1000.0;
    assert_eq!([at(0.1), at(0.45), at(0.8)], [0.0, 1.0, 0.5]);
    assert_eq!(
      EnvelopeContent::rms(&[0.0; 100], 1000).values(),
      [0.0; 20],
      "silence stays at 0"
    );
  }

  #[test]
  fn it_moves_through_its_spread_and_rests_without_its_assets() {
    let envelope = ExternalEnvelope::new(EnvelopeSource::sound("hits"), Spread::Float(10.0, 20.0));
    let mut assets = Assets::new();
    assets.insert_envelope(
      envelope.key(),
      PreparedEnvelope::new(&content(&[0.5]), AT_ONCE, Dynamics::slew(0.0, 0.0)),
    );
    let variables = Variables::new();
    let timing = Some(forever(1.0));
    let with = Env {
      assets: &assets,
      timing,
      ..env(0.0, &variables)
    };
    let without = Env {
      timing,
      ..env(0.0, &variables)
    };
    assert_eq!(
      Prop::<f32>::ExternalEnvelope(envelope.clone()).resolve(&with),
      15.0
    );
    assert_eq!(
      Prop::<f32>::ExternalEnvelope(envelope).resolve(&without),
      0.0
    );
  }

  #[test]
  fn a_slew_less_than_none_fails_the_check() {
    let envelope = ExternalEnvelope::new(EnvelopeSource::sound("hits"), Spread::Float(0.0, 1.0));
    assert!(envelope.clone().attack(0.1).key().check().is_ok());
    assert_eq!(
      envelope.clone().release(-0.1).key().check(),
      Err(SceneError::NegativeSlew {
        sound: "hits".into()
      })
    );
    assert!(envelope.attack(f32::NAN).key().check().is_err());
  }

  #[test]
  fn a_threshold_outside_the_curve_or_a_ratio_under_one_fails_the_check() {
    let envelope = ExternalEnvelope::new(EnvelopeSource::sound("hits"), Spread::Float(0.0, 1.0));
    assert!(envelope.clone().threshold(0.3).ratio(4.0).key().check().is_ok());
    assert_eq!(
      envelope.clone().threshold(1.5).key().check(),
      Err(SceneError::NoGate {
        sound: "hits".into()
      })
    );
    assert!(envelope.clone().threshold(f32::NAN).key().check().is_err());
    assert!(envelope.threshold(0.3).ratio(0.5).key().check().is_err());
  }

  #[test]
  fn a_gate_shuts_below_its_threshold_and_a_ratio_slopes_it() {
    let gate = ExternalEnvelope::new(EnvelopeSource::sound("hits"), Spread::Float(0.0, 1.0))
      .threshold(0.5)
      .dynamics();
    assert_eq!([gate.gated(0.49), gate.gated(0.5), gate.gated(0.8)], [0.0, 0.5, 0.8]);
    let sloped = Dynamics { ratio: 2.0, ..gate };
    assert_eq!(sloped.gated(0.25), 0.125, "half the threshold comes through at a quarter of it");
    assert_eq!(sloped.gated(0.5), 0.5, "it meets the curve at the threshold");
    assert_eq!(Dynamics::slew(0.0, 0.0).gated(0.1), 0.1, "no threshold lets everything through");
  }

  #[test]
  fn gain_turns_the_curve_up_before_the_gate_and_stops_at_the_peak() {
    let envelope = ExternalEnvelope::new(EnvelopeSource::sound("hits"), Spread::Float(0.0, 1.0));
    let doubled = envelope.clone().gain(20.0 * 2f32.log10()).threshold(0.5).dynamics();
    assert!((doubled.level(0.3) - 0.6).abs() < 1e-5, "0.3 doubled is over the threshold");
    assert_eq!(doubled.level(0.2), 0.0, "0.2 doubled is still under it");
    assert_eq!(doubled.level(0.8), 1.0, "past the peak stays at it");
    assert!(envelope.clone().gain(-6.0).key().check().is_ok());
    assert!(envelope.gain(f32::INFINITY).key().check().is_err());
  }

  #[test]
  fn a_gated_curve_releases_down_to_nothing_rather_than_stopping_at_the_threshold() {
    // loud, then quiet under the threshold: the release carries it down from the loud value
    let dynamics = Dynamics {
      threshold: 0.5,
      ratio: f32::INFINITY,
      ..Dynamics::slew(0.0, 0.4)
    };
    let prepared = PreparedEnvelope::new(&content(&[1.0, 0.3, 0.3, 0.3, 0.3, 0.3]), AT_ONCE, dynamics);
    assert_eq!(
      heights(&prepared, forever(10.0), &[0.0, 0.1, 0.2, 0.3, 0.4, 0.5]),
      [1.0, 0.75, 0.5, 0.25, 0.0, 0.0]
    );
  }

  #[test]
  fn it_round_trips_through_ron_with_defaults_left_out() {
    let plain = ExternalEnvelope::new(EnvelopeSource::sound("hits"), Spread::Float(0.0, 1.0));
    let slewed = plain.clone().attack(0.01).release(0.2);
    let gated = plain.clone().gain(6.0).threshold(0.25);
    let sloped = plain.clone().threshold(0.25).ratio(3.0);
    for envelope in [plain, slewed, gated, sloped] {
      let prop = Prop::<f32>::ExternalEnvelope(envelope.clone());
      let written = file::save(&prop).unwrap();
      let Prop::ExternalEnvelope(read) = file::load::<Prop<f32>>(&written).unwrap() else {
        panic!("{written}");
      };
      assert_eq!(read, envelope);
      assert!(!written.contains("analysis"), "{written}");
      assert_eq!(
        written.contains("attack"),
        envelope.attack != 0.0,
        "{written}"
      );
      assert_eq!(written.contains("threshold"), envelope.threshold != 0.0, "{written}");
      assert_eq!(written.contains("gain"), envelope.gain != 0.0, "{written}");
      assert_eq!(written.contains("ratio"), envelope.ratio.is_some(), "{written}");
    }
  }

  #[test]
  fn one_on_the_music_round_trips_through_ron_with_its_band() {
    let kick = ExternalEnvelope::new(
      EnvelopeSource::Music {
        analysis: Analysis::Band(Band::Kick),
      },
      Spread::Float(0.0, 1.0),
    );
    let custom = ExternalEnvelope::new(
      EnvelopeSource::Music {
        analysis: Analysis::Band(Band::Custom { from: 60, to: 120 }),
      },
      Spread::Float(0.0, 1.0),
    );
    let loudness = ExternalEnvelope::new(
      EnvelopeSource::Music {
        analysis: Analysis::Rms,
      },
      Spread::Float(0.0, 1.0),
    );
    for envelope in [loudness, kick, custom] {
      let prop = Prop::<f32>::ExternalEnvelope(envelope.clone());
      let written = file::save(&prop).unwrap();
      let Prop::ExternalEnvelope(read) = file::load::<Prop<f32>>(&written).unwrap() else {
        panic!("{written}");
      };
      assert_eq!(read, envelope, "{written}");
      assert!(read.key().check().is_ok());
    }
    let backwards = EnvelopeSource::Music {
      analysis: Analysis::Band(Band::Custom { from: 200, to: 100 }),
    };
    let envelope = ExternalEnvelope::new(backwards, Spread::Float(0.0, 1.0));
    assert!(matches!(envelope.key().check(), Err(SceneError::NoBand { .. })));
  }

  #[test]
  fn one_on_the_music_is_at_the_low_end_without_any() {
    let envelope = ExternalEnvelope::new(
      EnvelopeSource::Music {
        analysis: Analysis::Rms,
      },
      Spread::Float(10.0, 20.0),
    );
    let variables = crate::scene::Variables::new();
    let env = crate::scene::value::tests::env(0.0, &variables);
    assert_eq!(envelope.resolve::<f32>(&env), 10.0);
  }
}

