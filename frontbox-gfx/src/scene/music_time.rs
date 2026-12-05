/// Where the music playing is, for what keeps time with it, such as a [`Modulator`](crate::scene::Modulator) synced
/// to its beats
#[derive(Debug, Clone, PartialEq)]
pub struct MusicTime {
  /// Its name as music, such as `music/district.mp3`
  pub track: String,
  /// Seconds into the track's file. When a loop goes back to its start, this goes back with it.
  pub position: f64,
  /// Beats a minute, when its track file says
  pub bpm: Option<f64>,
  /// Seconds into the file where the first beat lands, which beats are counted from
  pub first_beat: f64,
}

impl MusicTime {
  /// Beats since the first beat: the whole number counts them, and the fraction is how far through the current one it
  /// is. Negative before the first beat. `None` without a tempo.
  pub fn beats(&self) -> Option<f64> {
    let bpm = self.bpm.filter(|bpm| bpm.is_finite() && *bpm > 0.0)?;
    Some((self.position - self.first_beat) * bpm / 60.0)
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
}
