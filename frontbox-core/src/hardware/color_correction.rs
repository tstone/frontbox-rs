use std::sync::LazyLock;

use crate::operator_config::*;

/// The correction for LEDs that aren't given one
pub static LIGHTS_CORRECTION: LazyLock<ColorCorrection> =
  LazyLock::new(|| ColorCorrection::new("Lights"));

/// Whether corrections are applied. Off sends every color as it is, to compare with and without. It's on each time the
/// app starts, so a machine isn't left uncorrected by a comparison that wasn't finished.
pub static COLOR_CORRECTION: LazyLock<Config<bool>> = LazyLock::new(|| {
  Config::new(
    "Color Correction",
    "Corrects lights and displays to show colors as they look on screen. Off is for comparing, and it's back on each time the machine starts.",
    true,
    Toggle,
  )
  .key("color_correction")
});

/// How an output turns a color into the value it's sent, so it looks like the color does in a browser (sRGB): a
/// gamma, a linear segment near black, a minimum, a gain for each of red, green, and blue, and an overall level.
///
/// Its defaults send values as they are (a gamma of 1.0). That suits LEDs on FAST's EXP boards, which already apply a
/// gamma of their own; a display that doesn't, such as a PIN2DMD, takes a higher one.
///
/// A correction is declared once and given to the LEDs and displays it applies to. Its values are operator configs,
/// so they're tuned on the machine and saved there; the values given here are their defaults. LEDs given no
/// correction use [`LIGHTS_CORRECTION`].
///
/// A correction belongs to an LED and what's in front of it, so the same LED behind a clear GI plastic and behind a
/// colored insert takes two.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// hardware_defs! {
///   pub GI_COLOR: ColorCorrection = ColorCorrection::new("GI").gains(1.0, 0.75, 0.85);
///
///   pub LEFT_SLING: LedDefinition = LedDefinition::single("gi_l_sling").correction(&GI_COLOR);
/// }
/// ```
#[derive(Clone, Debug)]
pub struct ColorCorrection {
  name: &'static str,
  gamma: Config<Hundredths>,
  linear_segment: Config<Percent>,
  minimum: Config<Percent>,
  /// Red, green, and blue. `None` for a correction that only sets brightness.
  gains: Option<[Config<Percent>; 3]>,
  level: Config<Percent>,
  keys: Keys,
}

impl ColorCorrection {
  /// `name` keys its configs (`"GI Gamma"`, `"GI Red Gain"`, ...), so it's unique among corrections, and renaming it
  /// loses the values saved under the old name
  pub fn new(name: &'static str) -> Self {
    let keys = Keys::new(name);
    Self {
      name,
      gamma: Self::gamma_config(&keys, DEFAULT_GAMMA),
      linear_segment: Self::linear_segment_config(&keys, 0.0),
      minimum: Self::minimum_config(&keys, 0.0),
      gains: Some(Self::gain_configs(&keys, [1.0; 3])),
      level: Self::level_config(&keys, 1.0),
      keys,
    }
  }

  /// The default gamma, from 1.0 (sent as it is) to 3.5
  pub fn gamma(mut self, gamma: f32) -> Self {
    self.gamma = Self::gamma_config(&self.keys, gamma);
    self
  }

  /// The default linear segment, from 0.0 (none) to 1.0: the share of the input range, up from black, that's sent in a
  /// straight line rather than on the gamma curve. The line meets the curve where it ends. Near black a gamma curve is
  /// so flat that dark values all come out as almost nothing; the line keeps them apart.
  pub fn linear_segment(mut self, below: f32) -> Self {
    self.linear_segment = Self::linear_segment_config(&self.keys, below);
    self
  }

  /// The default minimum, from 0.0 (none) to 1.0: the least a channel above black is sent at. For LEDs that show
  /// nothing below some value, so dark colors come out dim rather than off. Black stays off.
  pub fn minimum(mut self, minimum: f32) -> Self {
    self.minimum = Self::minimum_config(&self.keys, minimum);
    self
  }

  /// The default gain of red, green, and blue, each from 0.0 to 1.0. Lower the strongest channels until white is
  /// neutral.
  pub fn gains(mut self, red: f32, green: f32, blue: f32) -> Self {
    self.gains = Some(Self::gain_configs(&self.keys, [red, green, blue]));
    self
  }

  /// The default overall level, from 0.0 to 1.0
  pub fn level(mut self, level: f32) -> Self {
    self.level = Self::level_config(&self.keys, level);
    self
  }

  /// No gains, only gamma, linear segment, minimum, and level: for a light behind a colored insert, which passes one hue
  /// whatever it's sent
  pub fn brightness_only(mut self) -> Self {
    self.gains = None;
    self
  }

  /// Returns it as it is, so it can be declared in [`hardware_defs!`](crate::hardware_defs) with the lights it's for
  pub fn build(self) -> Self {
    self
  }

  pub fn name(&self) -> &'static str {
    self.name
  }

  /// Its configs, for listing in a menu
  pub fn configs(&self) -> Vec<&ConfigDefinition> {
    let mut configs = vec![
      self.gamma.display(),
      self.linear_segment.display(),
      self.minimum.display(),
    ];
    if let Some(gains) = &self.gains {
      configs.extend(gains.iter().map(Config::display));
    }
    configs.push(self.level.display());
    configs
  }

  /// Whether `key` is one of its configs, or [`COLOR_CORRECTION`], so a change to it changes what's sent
  pub fn uses_config(&self, key: &str) -> bool {
    key == COLOR_CORRECTION.display().key || self.configs().iter().any(|config| config.key == key)
  }

  /// Its current values, or [`ColorCorrectionValues::NONE`] while [`COLOR_CORRECTION`] is off
  pub fn resolve(&self, config: &ConfigCollection) -> ColorCorrectionValues {
    if !config.get(&COLOR_CORRECTION) {
      return ColorCorrectionValues::NONE;
    }
    let gain = |index: usize| {
      self
        .gains
        .as_ref()
        .map_or(1.0, |gains| config.get(&gains[index]).ratio())
    };
    ColorCorrectionValues {
      gamma: config.get(&self.gamma).value(),
      linear_segment: config.get(&self.linear_segment).ratio(),
      minimum: config.get(&self.minimum).ratio(),
      gains: [gain(0), gain(1), gain(2)],
      level: config.get(&self.level).ratio(),
    }
  }

  fn gamma_config(keys: &Keys, gamma: f32) -> Config<Hundredths> {
    Config::new(
      "Gamma",
      "Higher darkens the middle shades. Set it so the gray steps look evenly spaced. FAST LEDs apply their own, so theirs is usually best at 1.00.",
      Hundredths::from_f32(gamma.clamp(1.0, 3.5)),
      HundredthsRange {
        min: 100,
        max: 350,
        step: 5,
      },
    )
    .key(keys.gamma)
  }

  fn linear_segment_config(keys: &Keys, below: f32) -> Config<Percent> {
    Config::new(
      "Linear Segment",
      "Keeps the darkest shades apart. Raise it if the dark gray steps run together. 0% turns it off.",
      Percent::from_ratio(below),
      PercentRange,
    )
    .key(keys.linear_segment)
  }

  fn minimum_config(keys: &Keys, minimum: f32) -> Config<Percent> {
    Config::new(
      "Minimum",
      "The least anything above black is sent at. Raise it if lights stay dark on the first gray steps. Black stays off.",
      Percent::from_ratio(minimum),
      PercentRange,
    )
    .key(keys.minimum)
  }

  fn gain_configs(keys: &Keys, gains: [f32; 3]) -> [Config<Percent>; 3] {
    let gain = |index: usize, label: &'static str| {
      Config::new(
        label,
        "Lower the gain of the color white leans toward, until white has no tint",
        Percent::from_ratio(gains[index]),
        PercentRange,
      )
      .key(keys.gains[index])
    };
    [
      gain(0, "Red Gain"),
      gain(1, "Green Gain"),
      gain(2, "Blue Gain"),
    ]
  }

  fn level_config(keys: &Keys, level: f32) -> Config<Percent> {
    Config::new(
      "Level",
      "Overall brightness. On a DMD, keep it at 100% and dim the panel with its own setting, so it keeps all its shades.",
      Percent::from_ratio(level),
      PercentRange,
    )
    .key(keys.level)
  }
}

/// What a [`ColorCorrection`] is set to
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorCorrectionValues {
  pub gamma: f32,
  /// The share of the input range, up from black, sent in a straight line that meets the gamma curve where it ends.
  /// 0.0 is none.
  pub linear_segment: f32,
  /// The least a channel above black is sent at, from 0.0 to 1.0
  pub minimum: f32,
  /// Red, green, and blue, each from 0.0 to 1.0
  pub gains: [f32; 3],
  /// From 0.0 to 1.0
  pub level: f32,
}

impl ColorCorrectionValues {
  /// Sends every value as it is
  pub const NONE: Self = Self {
    gamma: 1.0,
    linear_segment: 0.0,
    minimum: 0.0,
    gains: [1.0; 3],
    level: 1.0,
  };

  /// `value` of a channel (0 red, 1 green, 2 blue) as the share of full output it's sent at, from 0.0 to 1.0
  pub fn channel(&self, channel: usize, value: u8) -> f32 {
    self.at_least_minimum(self.gains[channel] * self.level * self.curve(value))
  }

  /// `value` with everything but gain: for a single-channel light, which shows a brightness rather than one part of a
  /// color
  pub fn brightness(&self, value: u8) -> f32 {
    self.at_least_minimum(self.level * self.curve(value))
  }

  /// `value` on the gamma curve, with the linear segment near black
  fn curve(&self, value: u8) -> f32 {
    let input = value as f32 / 255.0;
    let end = self.linear_segment;
    if input < end {
      // a line from black to the curve at `end`
      input * end.powf(self.gamma - 1.0)
    } else {
      input.powf(self.gamma)
    }
  }

  /// `share` raised into the range from the minimum to full, after gain and level, as the LEDs it's for go dark below
  /// a value they're sent whatever the gain or level. Nothing (black, or a gain of 0) stays nothing.
  fn at_least_minimum(&self, share: f32) -> f32 {
    if share <= 0.0 {
      return 0.0;
    }
    self.minimum + (1.0 - self.minimum) * share
  }

  /// `value` of a channel scaled to `max`, rounded to the nearest level
  pub fn channel_to(&self, channel: usize, value: u8, max: u8) -> u8 {
    to_level(self.channel(channel, value), max)
  }

  /// `value` with gamma and level scaled to `max`, rounded to the nearest level
  pub fn brightness_to(&self, value: u8, max: u8) -> u8 {
    to_level(self.brightness(value), max)
  }
}

impl Default for ColorCorrectionValues {
  fn default() -> Self {
    Self::NONE
  }
}

fn to_level(share: f32, max: u8) -> u8 {
  (share.clamp(0.0, 1.0) * max as f32).round() as u8
}

const DEFAULT_GAMMA: f32 = 1.0;

/// A correction's config keys, made from its name once
#[derive(Clone, Debug)]
struct Keys {
  gamma: &'static str,
  linear_segment: &'static str,
  minimum: &'static str,
  gains: [&'static str; 3],
  level: &'static str,
}

impl Keys {
  fn new(name: &str) -> Self {
    // corrections are declared once, as statics, so these live as long as the app does anyway
    let key =
      |suffix: &str| -> &'static str { Box::leak(format!("{name} {suffix}").into_boxed_str()) };
    Self {
      gamma: key("Gamma"),
      linear_segment: key("Linear Segment"),
      minimum: key("Minimum"),
      gains: [key("Red Gain"), key("Green Gain"), key("Blue Gain")],
      level: key("Level"),
    }
  }
}

/// A number with two decimal places, stored in hundredths since configs are whole numbers
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hundredths(u16);

impl Hundredths {
  fn from_f32(value: f32) -> Self {
    Self((value * 100.0).round() as u16)
  }

  fn value(self) -> f32 {
    self.0 as f32 / 100.0
  }
}

impl ConfigType for Hundredths {
  fn to_value(&self) -> ConfigDomainValue {
    ConfigDomainValue::Int(self.0 as i64)
  }

  fn from_value(value: ConfigDomainValue) -> Self {
    match value {
      ConfigDomainValue::Int(v) => Self(v.clamp(0, u16::MAX as i64) as u16),
      other => panic!("config type mismatch: expected an int, got {other:?}"),
    }
  }

  fn display(&self) -> String {
    format!("{:.2}", self.value())
  }
}

struct HundredthsRange {
  min: i64,
  max: i64,
  step: i64,
}

impl IntoConfigDomain<Hundredths> for HundredthsRange {
  fn into_domain(self) -> ConfigDomain {
    ConfigDomain::Int {
      min: self.min,
      max: self.max,
      step: self.step,
    }
  }
}

/// 0 to 100
#[derive(Clone, Copy, Debug, PartialEq)]
struct Percent(u8);

impl Percent {
  fn from_ratio(ratio: f32) -> Self {
    Self((ratio.clamp(0.0, 1.0) * 100.0).round() as u8)
  }

  fn ratio(self) -> f32 {
    self.0 as f32 / 100.0
  }
}

impl ConfigType for Percent {
  fn to_value(&self) -> ConfigDomainValue {
    ConfigDomainValue::Int(self.0 as i64)
  }

  fn from_value(value: ConfigDomainValue) -> Self {
    match value {
      ConfigDomainValue::Int(v) => Self(v.clamp(0, 100) as u8),
      other => panic!("config type mismatch: expected an int, got {other:?}"),
    }
  }

  fn display(&self) -> String {
    format!("{}%", self.0)
  }
}

struct PercentRange;

impl IntoConfigDomain<Percent> for PercentRange {
  fn into_domain(self) -> ConfigDomain {
    ConfigDomain::Int {
      min: 0,
      max: 100,
      step: 1,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn none_sends_values_as_they_are() {
    for value in [0, 1, 128, 254, 255] {
      for channel in 0..3 {
        assert_eq!(
          ColorCorrectionValues::NONE.channel_to(channel, value, 255),
          value
        );
      }
    }
  }

  #[test]
  fn gamma_darkens_the_midtones_and_keeps_the_ends() {
    let values = ColorCorrectionValues {
      gamma: 2.2,
      ..ColorCorrectionValues::NONE
    };
    assert_eq!(values.channel_to(0, 0, 255), 0);
    assert_eq!(values.channel_to(0, 255, 255), 255);
    // sRGB middle gray is about a fifth of full light
    assert_eq!(values.channel_to(0, 128, 255), 56);
  }

  #[test]
  fn a_gain_scales_its_channel_and_brightness_ignores_it() {
    let values = ColorCorrectionValues {
      gains: [1.0, 0.5, 1.0],
      ..ColorCorrectionValues::NONE
    };
    assert_eq!(values.channel_to(1, 255, 255), 128);
    assert_eq!(values.channel_to(0, 255, 255), 255);
    assert_eq!(values.brightness_to(255, 255), 255);
  }

  #[test]
  fn values_scale_to_the_outputs_depth() {
    assert_eq!(ColorCorrectionValues::NONE.channel_to(0, 255, 63), 63);
    assert_eq!(ColorCorrectionValues::NONE.channel_to(0, 128, 63), 32);
  }

  #[test]
  fn a_linear_segment_lifts_dark_values_and_meets_the_curve_where_it_ends() {
    let curve = ColorCorrectionValues {
      gamma: 2.2,
      ..ColorCorrectionValues::NONE
    };
    let segment = ColorCorrectionValues {
      linear_segment: 0.2,
      ..curve
    };
    // on the gamma curve alone, 17 of 255 rounds to black on a 6-bit display
    assert_eq!(curve.channel_to(0, 17, 63), 0);
    assert_eq!(segment.channel_to(0, 17, 63), 1);
    // a straight line: twice the input is twice the output
    let ratio = segment.brightness(34) / segment.brightness(17);
    assert!((ratio - 2.0).abs() < 0.001, "{ratio}");
    // the same as the curve from where it ends
    assert_eq!(segment.brightness(51), curve.brightness(51));
    assert_eq!(segment.brightness(255), 1.0);
    // and no jump where it does
    // it ends at 51, 0.2 of 255
    let below = segment.brightness(50);
    let above = segment.brightness(51);
    assert!(above > below && above - below < 0.005, "{below} {above}");
  }

  #[test]
  fn a_minimum_raises_everything_above_black_and_leaves_black_off() {
    let values = ColorCorrectionValues {
      minimum: 0.12,
      gains: [1.0, 0.0, 1.0],
      ..ColorCorrectionValues::NONE
    };
    assert_eq!(values.channel_to(0, 0, 255), 0);
    // 1 of 255 goes out just above the minimum of 31 of 255
    assert_eq!(values.channel_to(0, 1, 255), 31);
    assert_eq!(values.channel_to(0, 255, 255), 255);
    // a channel turned off by its gain stays off
    assert_eq!(values.channel_to(1, 255, 255), 0);
    // steps above it stay in order
    assert!(values.channel(0, 17) < values.channel(0, 34));
  }

  #[test]
  fn configs_are_keyed_by_name_and_resolve_to_their_defaults() {
    let correction = ColorCorrection::new("Test Resolve")
      .gamma(2.5)
      .linear_segment(0.1)
      .gains(1.0, 0.75, 0.8)
      .level(0.9);
    let keys: Vec<_> = correction
      .configs()
      .iter()
      .map(|config| config.key)
      .collect();
    assert_eq!(
      keys,
      [
        "Test Resolve Gamma",
        "Test Resolve Linear Segment",
        "Test Resolve Minimum",
        "Test Resolve Red Gain",
        "Test Resolve Green Gain",
        "Test Resolve Blue Gain",
        "Test Resolve Level"
      ]
    );
    assert_eq!(
      correction.resolve(&ConfigCollection::default()),
      ColorCorrectionValues {
        gamma: 2.5,
        linear_segment: 0.1,
        minimum: 0.0,
        gains: [1.0, 0.75, 0.8],
        level: 0.9,
      }
    );
  }

  #[test]
  fn brightness_only_has_no_gains() {
    let correction = ColorCorrection::new("Test Brightness").brightness_only();
    // gamma, linear segment, minimum, and level
    assert_eq!(correction.configs().len(), 4);
    assert_eq!(
      correction.resolve(&ConfigCollection::default()).gains,
      [1.0; 3]
    );
  }

  #[test]
  fn a_changed_value_is_resolved() {
    let correction = ColorCorrection::new("Test Changed");
    let config = ConfigCollection::default();
    config.set(&correction.gamma, Hundredths(180));
    assert_eq!(correction.resolve(&config).gamma, 1.8);
    assert!(correction.uses_config("Test Changed Gamma"));
    assert!(!correction.uses_config("Lights Gamma"));
  }
}
