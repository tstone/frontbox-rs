use std::fmt;
use std::sync::Arc;

use crate::scene::{Analysis, Dynamics, SoundAnalysis};

/// Where the music playing is, for what keeps time with it, such as a [`Modulator`](crate::scene::Modulator) synced
/// to its beats, or an [`ExternalEnvelope`](crate::scene::ExternalEnvelope) following the music
#[derive(Debug, Clone, PartialEq)]
pub struct MusicTime {
  /// The track followed for its beats, by its name as music, such as `music/district.mp3`. Through a crossfade, it's
  /// the incoming track from halfway.
  pub track: String,
  /// Seconds into the followed track's file. When a loop goes back to its start, this goes back with it.
  pub position: f64,
  /// Beats a minute, when its track file says
  pub bpm: Option<f64>,
  /// Seconds into the file where the first beat lands, which beats are counted from
  pub first_beat: f64,
  /// Every track being heard: one, or two through a crossfade, each as loud as its fade has it
  pub heard: Vec<HeardMusic>,
}

impl MusicTime {
  /// Beats since the first beat: the whole number counts them, and the fraction is how far through the current one it
  /// is. Negative before the first beat. `None` without a tempo.
  pub fn beats(&self) -> Option<f64> {
    let bpm = self.bpm.filter(|bpm| bpm.is_finite() && *bpm > 0.0)?;
    Some((self.position - self.first_beat) * bpm / 60.0)
  }

  /// Where it is `seconds` later, each track having played on without looping or fading, as music played along with a
  /// scene from its start is
  pub fn later(&self, seconds: f64) -> Self {
    Self {
      position: self.position + seconds,
      heard: self
        .heard
        .iter()
        .map(|heard| HeardMusic {
          position: heard.position + seconds,
          ..heard.clone()
        })
        .collect(),
      ..self.clone()
    }
  }

  /// How loud the music is by `analysis`, gated and slewed by `dynamics`: each track heard, as loud as its fade has it,
  /// added together, from 0 to 1. A track without an analysis adds nothing.
  pub fn envelope(&self, analysis: Analysis, dynamics: Dynamics) -> f32 {
    self
      .heard
      .iter()
      .filter_map(|heard| {
        let followed = heard.analysis.as_ref()?.followed(analysis, dynamics);
        Some(followed.at(heard.position) * heard.volume)
      })
      .sum::<f32>()
      .clamp(0.0, 1.0)
  }
}

/// A music track being heard: where it is, how loud its fade has it, and its analysis
#[derive(Clone)]
pub struct HeardMusic {
  /// Seconds into the track's file
  pub position: f64,
  /// From 0, silent, to 1, as it plays once it's faded in
  pub volume: f32,
  /// `None` for a track that hasn't been analyzed, or whose analysis is out of date
  pub analysis: Option<Arc<SoundAnalysis>>,
}

impl PartialEq for HeardMusic {
  /// The same analysis is the same one loaded, rather than one with the same contents, which is many values long
  fn eq(&self, other: &Self) -> bool {
    let same = match (&self.analysis, &other.analysis) {
      (Some(a), Some(b)) => Arc::ptr_eq(a, b),
      (None, None) => true,
      _ => false,
    };
    self.position == other.position && self.volume == other.volume && same
  }
}

impl fmt::Debug for HeardMusic {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("HeardMusic")
      .field("position", &self.position)
      .field("volume", &self.volume)
      .field("analyzed", &self.analysis.is_some())
      .finish()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn at(position: f64, bpm: Option<f64>) -> MusicTime {
    MusicTime {
      track: "music/test.mp3".into(),
      position,
      bpm,
      first_beat: 0.5,
      heard: Vec::new(),
    }
  }

  #[test]
  fn beats_count_from_the_first_at_the_tempo() {
    assert_eq!(at(0.5, Some(120.0)).beats(), Some(0.0));
    assert_eq!(at(1.75, Some(120.0)).beats(), Some(2.5));
    assert_eq!(at(0.0, Some(120.0)).beats(), Some(-1.0));
  }

  #[test]
  fn without_a_tempo_there_are_no_beats() {
    assert_eq!(at(1.0, None).beats(), None);
    assert_eq!(at(1.0, Some(0.0)).beats(), None);
  }

  #[test]
  fn without_music_heard_an_envelope_is_silent() {
    assert_eq!(at(1.0, None).envelope(Analysis::Rms, Dynamics::slew(0.0, 0.0)), 0.0);
  }

  /// Two seconds of a tone that's silent for the first and full for the second, analyzed
  fn silent_then_loud() -> Arc<SoundAnalysis> {
    let rate = 8000;
    let samples: Vec<i16> = (0..rate * 2)
      .map(|frame| match frame < rate {
        true => 0,
        false => ((frame as f32 / rate as f32 * 200.0 * std::f32::consts::TAU).sin() * 16000.0) as i16,
      })
      .collect();
    let wav = crate::scene::sound::tests::wav(rate as u32, &samples);
    Arc::new(SoundAnalysis::analyze("tone.wav", wav).unwrap())
  }

  fn hearing(heard: Vec<HeardMusic>) -> MusicTime {
    MusicTime {
      heard,
      ..at(0.0, None)
    }
  }

  #[test]
  fn an_envelope_follows_each_track_heard_as_loud_as_its_fade_has_it() {
    let analysis = silent_then_loud();
    let track = |position, volume| HeardMusic {
      position,
      volume,
      analysis: Some(analysis.clone()),
    };
    let loudness = |music: &MusicTime| music.envelope(Analysis::Rms, Dynamics::slew(0.0, 0.0));
    assert!(loudness(&hearing(vec![track(0.5, 1.0)])) < 0.01, "silent there");
    assert!(loudness(&hearing(vec![track(1.5, 1.0)])) > 0.95, "loud there");
    let halfway = loudness(&hearing(vec![track(1.5, 0.5)]));
    assert!((halfway - 0.5).abs() < 0.05, "half faded in, {halfway}");
    // through a crossfade, the two add up
    let crossing = loudness(&hearing(vec![track(1.5, 0.5), track(1.5, 0.5)]));
    assert!(crossing > 0.95, "{crossing}");
    // one that hasn't been analyzed adds nothing
    let unknown = HeardMusic {
      position: 1.5,
      volume: 1.0,
      analysis: None,
    };
    assert_eq!(loudness(&hearing(vec![unknown])), 0.0);
  }

  #[test]
  fn an_envelope_on_the_music_is_slewed() {
    let analysis = silent_then_loud();
    let just_loud = hearing(vec![HeardMusic {
      position: 1.05,
      volume: 1.0,
      analysis: Some(analysis),
    }]);
    // 50ms into the loud second, with an attack of half a second, it's only a tenth of the way up
    let rising = just_loud.envelope(Analysis::Rms, Dynamics::slew(0.5, 0.0));
    assert!(rising > 0.05 && rising < 0.2, "{rising}");
  }
}
