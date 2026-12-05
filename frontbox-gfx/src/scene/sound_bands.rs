use crate::scene::external_envelope::{Decoded, rms_values, scaled_to_peak};
use crate::scene::{Band, EnvelopeContent};

/// The middle of each octave a sound's frequencies are split into, in Hz, from the lowest a kick reaches to the top of
/// what's heard. Each covers from half an octave below its middle to half an octave above.
pub const OCTAVES: [f32; 10] = [
  31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// A sound's loudness, and the loudness of each of its [`OCTAVES`], so the loudness of any [`Band`] of it can be had
/// without decoding it again
///
/// The octaves share one scale, the loudest moment of the loudest of them at 1, so they can be added together. A band
/// is then scaled to its own loudest.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundBands {
  /// [`Analysis::Rms`](crate::scene::Analysis::Rms) of the whole sound
  loudness: EnvelopeContent,
  /// The root mean square of each octave, in the order of [`OCTAVES`], at the loudness's rate
  octaves: Vec<Vec<f32>>,
}

impl SoundBands {
  /// The sound file in `bytes`, named `name`, whose extension hints at its format. Decodes the whole sound, and takes
  /// each octave through its filters, which takes a while for a long one. The error says why it couldn't be decoded.
  pub fn analyze(name: &str, bytes: Vec<u8>) -> Result<Self, String> {
    Ok(Self::of(&Decoded::new(name, bytes, true)?))
  }

  /// A sound decoded with its samples
  pub(crate) fn of(decoded: &Decoded) -> Self {
    let loudness = EnvelopeContent::rms(&decoded.power, decoded.rate);
    let mut octaves: Vec<Vec<f32>> = OCTAVES
      .iter()
      .map(|middle| rms_values(&octave_power(&decoded.mono, decoded.rate, *middle), decoded.rate).1)
      .collect();
    let peak = octaves.iter().flatten().copied().fold(0.0, f32::max);
    if peak > 0.0 {
      octaves.iter_mut().flatten().for_each(|value| *value /= peak);
    }
    Self { loudness, octaves }
  }

  /// One read back from a file, with each octave's values on the shared scale
  pub(crate) fn from_parts(loudness: EnvelopeContent, octaves: Vec<Vec<f32>>) -> Self {
    Self { loudness, octaves }
  }

  /// The loudness of the whole sound
  pub fn loudness(&self) -> &EnvelopeContent {
    &self.loudness
  }

  /// The loudness of each of [`OCTAVES`], on a scale they share
  pub fn octaves(&self) -> &[Vec<f32>] {
    &self.octaves
  }

  /// The loudness of `band`: the octaves in it added together, and scaled so its loudest is 1
  pub fn band(&self, band: Band) -> EnvelopeContent {
    let (from, to) = band.range();
    let picked = octaves_in(from, to);
    let length = self.loudness.values().len();
    let values = (0..length)
      .map(|index| {
        picked
          .iter()
          .filter_map(|octave| self.octaves.get(*octave)?.get(index))
          .map(|value| value * value)
          .sum::<f32>()
          .sqrt()
      })
      .collect();
    EnvelopeContent::new(self.loudness.rate(), scaled_to_peak(values))
  }
}

/// Which of [`OCTAVES`] a band from `from` to `to` Hz is made of: those whose middle is in it, or the nearest one to
/// its middle for a range too narrow to hold any
pub fn octaves_in(from: f32, to: f32) -> Vec<usize> {
  let within: Vec<usize> = (0..OCTAVES.len())
    .filter(|octave| (from..=to).contains(&OCTAVES[*octave]))
    .collect();
  if !within.is_empty() || !(from > 0.0 && to > 0.0) {
    return within;
  }
  // its middle, as a pitch is heard: halfway between in octaves
  let middle = (from * to).sqrt().log2();
  let nearest = (0..OCTAVES.len())
    .min_by(|a, b| {
      let off = |octave: &usize| (OCTAVES[*octave].log2() - middle).abs();
      off(a).total_cmp(&off(b))
    })
    .expect("there are octaves");
  vec![nearest]
}

/// The power of each of `samples`, `sample_rate` a second, in the octave around `middle` Hz: taken through two
/// Butterworth biquads at each of its edges, half an octave either side, which roll off at 24 dB an octave. An edge the
/// sample rate can't hold, at or above half of it, keeps everything below it and nothing above.
fn octave_power(samples: &[f32], sample_rate: u32, middle: f32) -> Vec<f32> {
  use biquad::{Biquad, Coefficients, DirectForm2Transposed, Q_BUTTERWORTH_F32, ToHertz, Type};

  let mut filtered = samples.to_vec();
  let half_octave = std::f32::consts::SQRT_2;
  for (kind, edge) in [(Type::HighPass, middle / half_octave), (Type::LowPass, middle * half_octave)] {
    match Coefficients::<f32>::from_params(kind, (sample_rate as f32).hz(), edge.hz(), Q_BUTTERWORTH_F32) {
      Ok(coefficients) => {
        for _ in 0..2 {
          let mut filter = DirectForm2Transposed::<f32>::new(coefficients);
          filtered.iter_mut().for_each(|sample| *sample = filter.run(*sample));
        }
      }
      Err(_) if kind == Type::HighPass => filtered.fill(0.0),
      Err(_) => {}
    }
  }
  filtered.iter().map(|sample| sample * sample).collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::scene::sound::tests::wav;

  const RATE: usize = 32_000;

  /// A second each of tones at each of `hz`, one after another
  fn tones(hz: &[f32]) -> Vec<u8> {
    let samples: Vec<i16> = hz
      .iter()
      .enumerate()
      .flat_map(|(second, hz)| {
        (0..RATE).map(move |frame| {
          let t = (second * RATE + frame) as f32 / RATE as f32;
          ((t * hz * std::f32::consts::TAU).sin() * i16::MAX as f32 * 0.5) as i16
        })
      })
      .collect();
    wav(RATE as u32, &samples)
  }

  /// The average of a curve over a second of the sound, away from its edges
  fn average(curve: &EnvelopeContent, second: usize) -> f32 {
    let per_second = curve.rate().round() as usize;
    let values = &curve.values()[second * per_second + per_second / 4..(second + 1) * per_second - per_second / 4];
    values.iter().sum::<f32>() / values.len() as f32
  }

  #[test]
  fn each_preset_hears_what_its_named_for() {
    // a kick's thump, a snare's body, and a hat's sizzle
    let bands = SoundBands::analyze("tones.wav", tones(&[60.0, 500.0, 10_000.0])).unwrap();
    for (band, second) in [(Band::Kick, 0), (Band::Snare, 1), (Band::Hats, 2)] {
      let curve = bands.band(band);
      for each in 0..3 {
        let heard = average(&curve, each);
        match each == second {
          true => assert!(heard > 0.8, "{band:?} hears its own tone at {heard}"),
          false => assert!(heard < 0.15, "{band:?} hears second {each}'s tone at {heard}"),
        }
      }
    }
    // loudness hears them all
    for second in 0..3 {
      assert!(average(bands.loudness(), second) > 0.8);
    }
  }

  #[test]
  fn a_custom_band_is_the_octaves_in_its_range() {
    let bands = SoundBands::analyze("tones.wav", tones(&[125.0, 4000.0])).unwrap();
    let low = bands.band(Band::Custom { from: 100, to: 300 });
    assert!(average(&low, 0) > 0.8 && average(&low, 1) < 0.15);
    // one wide enough for both hears both
    let wide = bands.band(Band::Custom { from: 100, to: 5000 });
    assert!(average(&wide, 0) > 0.5 && average(&wide, 1) > 0.5);
  }

  #[test]
  fn a_range_too_narrow_for_an_octave_takes_the_nearest() {
    assert_eq!(octaves_in(100.0, 300.0), [2, 3]);
    assert_eq!(octaves_in(70.0, 80.0), [1]);
    assert_eq!(octaves_in(40.0, 100.0), [1], "the kick preset");
    assert!(octaves_in(0.0, 0.0).is_empty());
  }
}
