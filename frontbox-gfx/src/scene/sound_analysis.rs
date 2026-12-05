use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::scene::external_envelope::{Decoded, slewed};
use crate::scene::{Analysis, DetectedTempo, EnvelopeContent, OCTAVES, SoundBands};

/// A sound analyzed ahead of time, so what follows it doesn't have to decode it: kept in a file beside a music track,
/// which can take seconds to decode. It has the sound's loudness and the loudness of each of its octaves, which any
/// [`Analysis`] comes from ([`SoundBands`]), and its tempo, as detected.
///
/// It knows which sound it's of by a fingerprint of the sound's file, so one that's been replaced since is known to be
/// out of date ([`Self::is_of`]).
///
/// The file is binary, all little-endian: `FBSA`, then the format's version as a `u16`, the sound's length in bytes as
/// a `u64` and its FNV-1a hash as a `u64`, the values a second as an `f32`, and how many values each curve has as a
/// `u32`. Then its tempo: a `u8` that's 1 for one detected, then its beats a minute, first beat, and sureness as `f32`s,
/// all 0 for none. Then the loudness, each value a `u16` from 0 for none to 65535 for its loudest. Then how many
/// octaves there are as a `u8`, and for each, its middle in Hz as an `f32` and its values: each a `u16` in decibels below
/// the loudest of any octave, from 1 at 96 dB below to 65535 at the loudest, with 0 for anything quieter. Decibels keep
/// the detail of the quietest octaves, which are many times quieter than the loudest.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundAnalysis {
  source: SourcePrint,
  bands: SoundBands,
  tempo: Option<DetectedTempo>,
  followed: FollowedCurves,
}

impl SoundAnalysis {
  /// The sound file in `bytes`, analyzed: its loudness, its octaves, and its tempo. `name` is the file's, whose
  /// extension hints at its format. Decodes the whole sound, which takes a while for a long one. The error says why it
  /// couldn't be decoded.
  pub fn analyze(name: &str, bytes: Vec<u8>) -> Result<Self, String> {
    let source = SourcePrint::of(&bytes);
    let decoded = Decoded::new(name, bytes, true)?;
    Ok(Self {
      source,
      bands: SoundBands::of(&decoded),
      tempo: DetectedTempo::detect(&decoded.mono, decoded.rate),
      followed: FollowedCurves::default(),
    })
  }

  /// The sound analyzed by `analysis`
  pub fn curve(&self, analysis: Analysis) -> EnvelopeContent {
    match analysis {
      Analysis::Rms => self.bands.loudness().clone(),
      Analysis::Band(band) => self.bands.band(band),
    }
  }

  /// The sound analyzed by `analysis` and slewed by `attack` and `release`, ready to sample at any moment, as an
  /// envelope following it does. Each is worked out the first time it's asked for, which is quick, and kept.
  pub fn followed(&self, analysis: Analysis, attack: f32, release: f32) -> Arc<FollowedCurve> {
    let key = (analysis, attack.to_bits(), release.to_bits());
    let mut kept = self.followed.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept
      .entry(key)
      .or_insert_with(|| {
        let curve = self.curve(analysis);
        Arc::new(FollowedCurve {
          rate: curve.rate(),
          values: slewed(&curve, attack, release).into(),
        })
      })
      .clone()
  }

  /// Its loudness, and that of each of its octaves
  pub fn bands(&self) -> &SoundBands {
    &self.bands
  }

  /// The sound's tempo, as detected. `None` for one without a steady beat.
  pub fn tempo(&self) -> Option<DetectedTempo> {
    self.tempo
  }

  /// Whether it's of the sound file in `bytes`, rather than one that's since replaced it
  pub fn is_of(&self, bytes: &[u8]) -> bool {
    self.source == SourcePrint::of(bytes)
  }

  /// Its file's contents
  pub fn to_bytes(&self) -> Vec<u8> {
    let loudness = self.bands.loudness();
    let length = loudness.values().len();
    let octaves = self.bands.octaves();
    let mut bytes = Vec::with_capacity(HEADER_LENGTH + (1 + octaves.len()) * length * 2 + octaves.len() * 4);
    bytes.extend(MAGIC);
    bytes.extend(VERSION.to_le_bytes());
    bytes.extend(self.source.length.to_le_bytes());
    bytes.extend(self.source.hash.to_le_bytes());
    bytes.extend(loudness.rate().to_le_bytes());
    bytes.extend((length as u32).to_le_bytes());
    let tempo = self
      .tempo
      .map_or([0.0; 3], |tempo| [tempo.bpm, tempo.first_beat, tempo.sureness]);
    bytes.push(self.tempo.is_some() as u8);
    tempo
      .iter()
      .for_each(|value| bytes.extend(value.to_le_bytes()));
    for value in loudness.values() {
      bytes.extend(((value.clamp(0.0, 1.0) * u16::MAX as f32).round() as u16).to_le_bytes());
    }
    bytes.push(octaves.len() as u8);
    for (middle, values) in OCTAVES.iter().zip(octaves) {
      bytes.extend(middle.to_le_bytes());
      for value in values {
        bytes.extend(to_decibels(*value).to_le_bytes());
      }
    }
    bytes
  }

  /// One read back from its file's contents. The error says why they aren't one, such as a version this doesn't read.
  pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
    let mut reader = Reader(bytes);
    if reader.take(MAGIC.len())? != MAGIC {
      return Err("it isn't a sound analysis".into());
    }
    let version = u16::from_le_bytes(reader.array()?);
    if version != VERSION {
      return Err(format!(
        "it's version {version}, where version {VERSION} is read, so it needs analyzing again"
      ));
    }
    let source = SourcePrint {
      length: u64::from_le_bytes(reader.array()?),
      hash: u64::from_le_bytes(reader.array()?),
    };
    let rate = f32::from_le_bytes(reader.array()?);
    let length = u32::from_le_bytes(reader.array()?) as usize;
    let detected = reader.take(1)?[0] == 1;
    let mut value = || reader.array().map(f32::from_le_bytes);
    let (bpm, first_beat, sureness) = (value()?, value()?, value()?);
    let tempo = detected.then_some(DetectedTempo {
      bpm,
      first_beat,
      sureness,
    });
    let loudness = reader
      .take(length * 2)?
      .chunks_exact(2)
      .map(|pair| u16::from_le_bytes([pair[0], pair[1]]) as f32 / u16::MAX as f32)
      .collect();
    let count = reader.take(1)?[0] as usize;
    let mut octaves = Vec::with_capacity(count);
    for _ in 0..count {
      // the middle of each, which is always that of `OCTAVES` in turn
      reader.array::<4>()?;
      octaves.push(
        reader
          .take(length * 2)?
          .chunks_exact(2)
          .map(|pair| from_decibels(u16::from_le_bytes([pair[0], pair[1]])))
          .collect(),
      );
    }
    Ok(Self {
      source,
      bands: SoundBands::from_parts(EnvelopeContent::new(rate, loudness), octaves),
      tempo,
      followed: FollowedCurves::default(),
    })
  }
}

/// A sound analyzed and slewed, from [`SoundAnalysis::followed`], to sample at any moment of the sound
#[derive(Debug, Clone, PartialEq)]
pub struct FollowedCurve {
  rate: f32,
  values: Arc<[f32]>,
}

impl FollowedCurve {
  /// Its height `seconds` into the sound, from 0 to 1, between the values either side. 0 before the start and past the
  /// end.
  pub fn at(&self, seconds: f64) -> f32 {
    let place = seconds * f64::from(self.rate);
    if !(place >= 0.0) {
      return 0.0;
    }
    let index = place.floor() as usize;
    let (Some(before), after) = (self.values.get(index), self.values.get(index + 1)) else {
      return 0.0;
    };
    let after = after.copied().unwrap_or(*before);
    before + (after - before) * (place - index as f64) as f32
  }
}

/// The curves a [`SoundAnalysis`] has worked out for following it, by analysis, attack, and release. Kept with it as
/// they're asked for, so they aren't part of what it is: a clone starts without them, and any two are the same.
#[derive(Default)]
struct FollowedCurves(Mutex<HashMap<(Analysis, u32, u32), Arc<FollowedCurve>>>);

impl Clone for FollowedCurves {
  fn clone(&self) -> Self {
    Self::default()
  }
}

impl PartialEq for FollowedCurves {
  fn eq(&self, _: &Self) -> bool {
    true
  }
}

impl fmt::Debug for FollowedCurves {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("FollowedCurves")
  }
}

/// What a file starts with
const MAGIC: &[u8; 4] = b"FBSA";

/// The version of the file's format, raised with any change to it
const VERSION: u16 = 3;

/// Bytes before the loudness
const HEADER_LENGTH: usize = 4 + 2 + 8 + 8 + 4 + 4 + 1 + 3 * 4;

/// The quietest an octave is kept, in decibels below the loudest
const DECIBEL_FLOOR: f32 = 96.0;

/// A value from 0 to 1, as a file keeps an octave's
fn to_decibels(value: f32) -> u16 {
  if value <= 0.0 {
    return 0;
  }
  let below = (20.0 * value.min(1.0).log10()).max(-DECIBEL_FLOOR);
  if below <= -DECIBEL_FLOOR {
    return 0;
  }
  1 + ((below + DECIBEL_FLOOR) / DECIBEL_FLOOR * (u16::MAX - 1) as f32).round() as u16
}

/// An octave's value as a file keeps it, from 0 to 1
fn from_decibels(kept: u16) -> f32 {
  if kept == 0 {
    return 0.0;
  }
  let below = (kept - 1) as f32 / (u16::MAX - 1) as f32 * DECIBEL_FLOOR - DECIBEL_FLOOR;
  10f32.powf(below / 20.0)
}

/// Enough of a sound file to tell it from another: its length, and an FNV-1a hash of its contents
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourcePrint {
  length: u64,
  hash: u64,
}

impl SourcePrint {
  fn of(bytes: &[u8]) -> Self {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
      (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    Self {
      length: bytes.len() as u64,
      hash,
    }
  }
}

/// Reads a file's contents from the start, a piece at a time
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
  fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
    if self.0.len() < count {
      return Err("it's cut short".into());
    }
    let (taken, rest) = self.0.split_at(count);
    self.0 = rest;
    Ok(taken)
  }

  fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
    Ok(self.take(N)?.try_into().expect("taken to length"))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::scene::Band;
  use crate::scene::sound::tests::wav;

  /// A second each of a 60 Hz tone, a 500 Hz one, and a 10 kHz one, at 32 kHz
  fn low_mid_high() -> Vec<u8> {
    let rate = 32_000;
    let tone = |hz: f32, second: usize| {
      (0..rate).map(move |frame| {
        let t = (second * rate + frame) as f32 / rate as f32;
        ((t * hz * std::f32::consts::TAU).sin() * i16::MAX as f32 * 0.5) as i16
      })
    };
    let samples: Vec<i16> = tone(60.0, 0)
      .chain(tone(500.0, 1))
      .chain(tone(10_000.0, 2))
      .collect();
    wav(rate as u32, &samples)
  }

  #[test]
  fn it_reads_back_what_it_writes() {
    let sound = low_mid_high();
    let mut analysis = SoundAnalysis::analyze("tones.wav", sound.clone()).unwrap();
    analysis.tempo = Some(DetectedTempo {
      bpm: 128.5,
      first_beat: 0.42,
      sureness: 0.8,
    });
    let read = SoundAnalysis::from_bytes(&analysis.to_bytes()).unwrap();
    assert!(read.is_of(&sound));
    assert_eq!(read.tempo(), analysis.tempo);
    let bands = [Band::Kick, Band::Snare, Band::Hats, Band::Custom { from: 300, to: 3000 }];
    for of in [Analysis::Rms].into_iter().chain(bands.map(Analysis::Band)) {
      let (written, back) = (analysis.curve(of), read.curve(of));
      assert_eq!(written.rate(), back.rate());
      assert_eq!(written.values().len(), back.values().len());
      let furthest = written
        .values()
        .iter()
        .zip(back.values())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
      assert!(furthest < 1e-3, "{of:?} is off by {furthest}");
    }
  }

  #[test]
  fn an_octave_is_kept_in_decibels_down_to_96_below() {
    for value in [1.0, 0.5, 0.01, 0.0001] {
      let back = from_decibels(to_decibels(value));
      assert!((back - value).abs() / value < 0.001, "{value} came back as {back}");
    }
    assert_eq!(to_decibels(0.0), 0);
    assert_eq!(from_decibels(to_decibels(1e-6)), 0.0, "quieter than the floor is none");
  }

  #[test]
  fn it_knows_when_its_sound_has_been_replaced() {
    let sound = low_mid_high();
    let analysis = SoundAnalysis::analyze("tones.wav", sound.clone()).unwrap();
    let mut changed = sound.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(analysis.is_of(&sound));
    assert!(!analysis.is_of(&changed));
  }

  #[test]
  fn what_isnt_an_analysis_says_why() {
    assert!(SoundAnalysis::from_bytes(b"nope").is_err());
    let written = SoundAnalysis::analyze("tones.wav", low_mid_high())
      .unwrap()
      .to_bytes();
    let mut older = written.clone();
    older[4] = 2;
    assert!(SoundAnalysis::from_bytes(&older).unwrap_err().contains("analyzing again"));
    assert!(SoundAnalysis::from_bytes(&written[..written.len() - 1]).is_err());
  }
}
