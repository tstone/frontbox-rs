use crate::scene::{Analysis, Decoded, DetectedTempo, EnvelopeContent};

/// A sound analyzed ahead of time, by every [`Analysis`], so what follows it doesn't have to decode it: kept in a file
/// beside a music track, which can take seconds to decode. It also has the sound's tempo, as detected.
///
/// It knows which sound it's of by a fingerprint of the sound's file, so one that's been replaced since is known to be
/// out of date ([`Self::is_of`]).
///
/// The file is binary, all little-endian: `FBSA`, then the format's version as a `u16`, the sound's length in bytes as
/// a `u64` and its FNV-1a hash as a `u64`, the values a second as an `f32`, how many values each analysis has as a
/// `u32`, and how many analyses there are as a `u8`. Then its tempo: a `u8` that's 1 for one detected, then its beats
/// a minute, first beat, and sureness as `f32`s, all 0 for none. Then for each analysis, its place in [`Analysis::ALL`]
/// as a `u8` and its values, each a `u16` from 0 for none to 65535 for its loudest. Version 1, without the tempo, is
/// still read.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundAnalysis {
  source: SourcePrint,
  /// In the order of [`Analysis::ALL`], each the same length at the same rate
  curves: Vec<(Analysis, EnvelopeContent)>,
  tempo: Option<DetectedTempo>,
}

impl SoundAnalysis {
  /// The sound file in `bytes`, analyzed by every [`Analysis`]. `name` is the file's, whose extension hints at its
  /// format. Decodes the whole sound, which takes a while for a long one. The error says why it couldn't be decoded.
  pub fn analyze(name: &str, bytes: Vec<u8>) -> Result<Self, String> {
    let source = SourcePrint::of(&bytes);
    let decoded = Decoded::new(name, bytes, true)?;
    Ok(Self {
      source,
      curves: Analysis::ALL
        .into_iter()
        .map(|analysis| (analysis, EnvelopeContent::of(&decoded, analysis)))
        .collect(),
      tempo: DetectedTempo::detect(&decoded.mono, decoded.rate),
    })
  }

  /// The curve of one of its analyses
  pub fn curve(&self, analysis: Analysis) -> Option<&EnvelopeContent> {
    self
      .curves
      .iter()
      .find(|(each, _)| *each == analysis)
      .map(|(_, curve)| curve)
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
    let (rate, length) = self
      .curves
      .first()
      .map_or((0.0, 0), |(_, curve)| (curve.rate(), curve.values().len()));
    let mut bytes = Vec::with_capacity(HEADER_LENGTH + self.curves.len() * (1 + length * 2));
    bytes.extend(MAGIC);
    bytes.extend(VERSION.to_le_bytes());
    bytes.extend(self.source.length.to_le_bytes());
    bytes.extend(self.source.hash.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((length as u32).to_le_bytes());
    bytes.push(self.curves.len() as u8);
    let tempo = self.tempo.map_or([0.0; 3], |tempo| [tempo.bpm, tempo.first_beat, tempo.sureness]);
    bytes.push(self.tempo.is_some() as u8);
    tempo.iter().for_each(|value| bytes.extend(value.to_le_bytes()));
    for (analysis, curve) in &self.curves {
      bytes.push(analysis_index(*analysis));
      for value in curve.values() {
        bytes.extend(((value.clamp(0.0, 1.0) * u16::MAX as f32).round() as u16).to_le_bytes());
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
    if !(1..=VERSION).contains(&version) {
      return Err(format!("it's version {version}, where version {VERSION} is read"));
    }
    let source = SourcePrint {
      length: u64::from_le_bytes(reader.array()?),
      hash: u64::from_le_bytes(reader.array()?),
    };
    let rate = f32::from_le_bytes(reader.array()?);
    let length = u32::from_le_bytes(reader.array()?) as usize;
    let count = reader.take(1)?[0];
    let tempo = match version {
      1 => None,
      _ => {
        let detected = reader.take(1)?[0] == 1;
        let mut value = || reader.array().map(f32::from_le_bytes);
        let (bpm, first_beat, sureness) = (value()?, value()?, value()?);
        detected.then_some(DetectedTempo {
          bpm,
          first_beat,
          sureness,
        })
      }
    };
    let mut curves = Vec::with_capacity(count as usize);
    for _ in 0..count {
      let index = reader.take(1)?[0];
      let analysis = *Analysis::ALL
        .get(index as usize)
        .ok_or_else(|| format!("it has an analysis this doesn't know, number {index}"))?;
      let values = reader
        .take(length * 2)?
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]) as f32 / u16::MAX as f32)
        .collect();
      curves.push((analysis, EnvelopeContent::new(rate, values)));
    }
    Ok(Self {
      source,
      curves,
      tempo,
    })
  }
}

/// What a file starts with
const MAGIC: &[u8; 4] = b"FBSA";

/// The version of the file's format, raised with any change to it
const VERSION: u16 = 2;

/// Bytes before the first analysis
const HEADER_LENGTH: usize = 4 + 2 + 8 + 8 + 4 + 4 + 1 + 1 + 3 * 4;

fn analysis_index(analysis: Analysis) -> u8 {
  Analysis::ALL
    .iter()
    .position(|each| *each == analysis)
    .expect("every analysis is in ALL") as u8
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
  use crate::scene::sound::tests::wav;

  /// A second each of a 60 Hz tone, a 600 Hz one, and a 6 kHz one, at 16 kHz
  fn low_mid_high() -> Vec<u8> {
    let rate = 16_000;
    let tone = |hz: f32, second: usize| {
      (0..rate).map(move |frame| {
        let t = (second * rate + frame) as f32 / rate as f32;
        ((t * hz * std::f32::consts::TAU).sin() * i16::MAX as f32 * 0.5) as i16
      })
    };
    let samples: Vec<i16> = tone(60.0, 0).chain(tone(600.0, 1)).chain(tone(6000.0, 2)).collect();
    wav(rate as u32, &samples)
  }

  /// The average of a curve over a second of the sound
  fn average(analysis: &SoundAnalysis, of: Analysis, second: usize) -> f32 {
    let curve = analysis.curve(of).unwrap();
    let per_second = curve.rate().round() as usize;
    // away from the edges, where the filters settle and the windows overlap the other tone
    let values = &curve.values()[second * per_second + per_second / 4..(second + 1) * per_second - per_second / 4];
    values.iter().sum::<f32>() / values.len() as f32
  }

  #[test]
  fn each_band_follows_what_sounds_in_it() {
    let analysis = SoundAnalysis::analyze("tones.wav", low_mid_high()).unwrap();
    // each tone fills its own band, and barely reaches the others
    for (band, second) in [(Analysis::Bass, 0), (Analysis::Mid, 1), (Analysis::High, 2)] {
      for each in 0..3 {
        let heard = average(&analysis, band, each);
        match each == second {
          true => assert!(heard > 0.8, "{band:?} hears its own tone at {heard}"),
          false => assert!(heard < 0.15, "{band:?} hears second {each}'s tone at {heard}"),
        }
      }
    }
    // loudness hears them all
    for second in 0..3 {
      assert!(average(&analysis, Analysis::Rms, second) > 0.8);
    }
  }

  #[test]
  fn it_reads_back_what_it_writes() {
    let sound = low_mid_high();
    let analysis = SoundAnalysis::analyze("tones.wav", sound.clone()).unwrap();
    let read = SoundAnalysis::from_bytes(&analysis.to_bytes()).unwrap();
    assert!(read.is_of(&sound));
    for of in Analysis::ALL {
      let (written, back) = (analysis.curve(of).unwrap(), read.curve(of).unwrap());
      assert_eq!(written.rate(), back.rate());
      assert_eq!(written.values().len(), back.values().len());
      let furthest = written
        .values()
        .iter()
        .zip(back.values())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
      assert!(furthest < 1e-4, "{of:?} is off by {furthest}");
    }
  }

  #[test]
  fn its_tempo_is_kept_in_the_file_and_one_before_tempos_reads_without() {
    let mut analysis = SoundAnalysis::analyze("tones.wav", low_mid_high()).unwrap();
    analysis.tempo = Some(DetectedTempo {
      bpm: 128.5,
      first_beat: 0.42,
      sureness: 0.8,
    });
    let written = analysis.to_bytes();
    let current = SoundAnalysis::from_bytes(&written).unwrap();
    assert_eq!(current.tempo(), analysis.tempo);

    // version 1 had nothing between the count of analyses and the first of them
    let mut version_1 = written.clone();
    version_1[4..6].copy_from_slice(&1u16.to_le_bytes());
    version_1.drain(31..31 + 13);
    let read = SoundAnalysis::from_bytes(&version_1).unwrap();
    assert_eq!(read.tempo(), None);
    assert_eq!(read.curve(Analysis::Bass), current.curve(Analysis::Bass));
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
    let mut newer = SoundAnalysis::analyze("tones.wav", low_mid_high()).unwrap().to_bytes();
    newer[4] = 9;
    assert!(SoundAnalysis::from_bytes(&newer).unwrap_err().contains("version 9"));
    let written = SoundAnalysis::analyze("tones.wav", low_mid_high()).unwrap().to_bytes();
    assert!(SoundAnalysis::from_bytes(&written[..written.len() - 1]).is_err());
  }
}
