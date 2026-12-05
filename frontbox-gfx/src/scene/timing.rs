use serde::{Deserialize, Serialize};

use crate::animation::Cycle;
use crate::scene::SceneError;

/// How far [`Timing::cycle_time`] keeps times from the edges of a cycle, as a fraction of it, so float rounding doesn't
/// push them into the neighboring cycle
const CYCLE_MARGIN: f32 = 1e-4;

/// How long an animated scene runs, and how many times. A scene without a timing is static: only its variables can change
/// it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Timing {
  /// Seconds per cycle
  pub duration: f32,
  /// How many times to play. Each set of keyframes can also loop on its own within a cycle.
  #[serde(default)]
  pub cycle: Cycle,
  /// What's shown once every cycle has played
  #[serde(default, skip_serializing_if = "EndBehavior::is_clear")]
  #[cfg_attr(feature = "ts", ts(as = "Option<EndBehavior>", optional))]
  pub end: EndBehavior,
  /// Beats a minute it was written at, for a scene that keeps time with the music: while music with a tempo plays, it
  /// plays faster or slower to match it, so what's on a beat stays on the beat. Its sounds start where they're placed
  /// on that faster or slower timeline, and play as recorded. Without music, or without this, it plays as written.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[cfg_attr(feature = "ts", ts(optional))]
  pub tempo: Option<f32>,
  /// For one that repeats and has a tempo: while music with a tempo plays, where it is in its cycle is taken from how
  /// many beats the music is past its first, rather than from when it started. Its cycles start every so many beats of
  /// the music, as many as a cycle is long, so its first bar lands on a bar of the music however late it started,
  /// joining its cycle partway. Without music, it plays from its start as written.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
  pub aligned_to_beats: bool,
}

impl Timing {
  pub fn new(duration: f32, cycle: Cycle) -> Self {
    Self {
      duration,
      cycle,
      end: EndBehavior::Clear,
      tempo: None,
      aligned_to_beats: false,
    }
  }

  pub fn end(mut self, end: EndBehavior) -> Self {
    self.end = end;
    self
  }

  /// Keeps time with the music, written at `bpm` beats a minute
  pub fn tempo(mut self, bpm: f32) -> Self {
    self.tempo = Some(bpm);
    self
  }

  /// Takes where it is in its cycle from the music's beats, for one that repeats
  /// ([`aligned_to_beats`](Self::aligned_to_beats)). It needs a tempo.
  pub fn aligned_to_beats(mut self) -> Self {
    self.aligned_to_beats = true;
    self
  }

  /// Seconds into its cycle it is with the music `beats` past its first beat, for one that repeats and is aligned to
  /// beats. `None` for one that isn't, or without a tempo. Before the music's first beat, it counts back from it.
  pub fn aligned_time(&self, beats: f64) -> Option<f32> {
    let tempo = self.tempo.filter(|tempo| *tempo > 0.0)?;
    if !(self.aligned_to_beats && self.repeats() && beats.is_finite()) {
      return None;
    }
    let cycle_beats = f64::from(self.duration) * f64::from(tempo) / 60.0;
    Some((beats.rem_euclid(cycle_beats) * 60.0 / f64::from(tempo)) as f32)
  }

  /// How much faster than written it plays with music at `bpm` beats a minute playing: 1 without a tempo of its own,
  /// or without one for the music
  pub fn speed_with_music(&self, bpm: Option<f64>) -> f32 {
    match (self.tempo, bpm) {
      (Some(tempo), Some(bpm)) if tempo > 0.0 && bpm.is_finite() && bpm > 0.0 => {
        (bpm / f64::from(tempo)) as f32
      }
      _ => 1.0,
    }
  }

  /// Errors if the duration isn't a positive number, there's a tempo that isn't, or it's aligned to beats without one
  pub fn check(&self) -> Result<(), SceneError> {
    if !(self.duration.is_finite() && self.duration > 0.0) {
      return Err(SceneError::NoDuration);
    }
    match self.tempo {
      Some(tempo) if !(tempo.is_finite() && tempo > 0.0) => Err(SceneError::NoTempo),
      None if self.aligned_to_beats => Err(SceneError::AlignedWithoutTempo),
      _ => Ok(()),
    }
  }

  /// Whether more than one cycle plays
  pub(crate) fn repeats(&self) -> bool {
    !self.cycle.is_last(0)
  }

  pub(crate) fn local_time(&self, time: f32) -> f32 {
    self.cycle.local_time(time, self.duration)
  }

  pub fn cycle_index(&self, time: f32) -> u32 {
    self.cycle.index(time, self.duration)
  }

  pub(crate) fn is_last_cycle(&self, cycle: u32) -> bool {
    self.cycle.is_last(cycle)
  }

  pub fn is_complete(&self, time: f32) -> bool {
    self.cycle.is_complete(time, self.duration)
  }

  /// Seconds for every cycle to play, or `None` if it repeats forever
  pub fn length(&self) -> Option<f32> {
    match self.cycle {
      Cycle::Once => Some(self.duration),
      Cycle::Times(n) => Some(self.duration * n as f32),
      Cycle::Forever => None,
    }
  }

  /// Set to play 3 cycles, for previewing a typical cycle with neighbors on both sides (so random picks can blend across
  /// its edges). One that only plays once is unchanged. Use with [`Self::middle_cycle_time`].
  pub fn middle_cycle(self) -> Self {
    match self.repeats() {
      true => Self {
        cycle: Cycle::Times(3),
        ..self
      },
      false => self,
    }
  }

  /// Converts a time within a cycle to scene time in the middle cycle of [`Self::middle_cycle`]
  pub fn middle_cycle_time(&self, time: f32) -> f32 {
    self.cycle_time(1, time)
  }

  /// Converts a time within cycle number `cycle` to scene time. `time` can be the cycle's full duration and still land in
  /// that cycle. A cycle past the last is treated as the last. One that only plays once has only the one.
  pub fn cycle_time(&self, cycle: u32, time: f32) -> f32 {
    if !self.repeats() {
      return time;
    }
    let cycle = match self.cycle {
      Cycle::Times(times) => cycle.min(times - 1),
      _ => cycle,
    };
    self.duration * (cycle as f32 + (time / self.duration).clamp(CYCLE_MARGIN, 1.0 - CYCLE_MARGIN))
  }
}

/// What's shown once a scene has played every cycle
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EndBehavior {
  /// Nothing: it goes away
  #[default]
  Clear,
  /// Its last moment, until it's stopped
  Hold,
}

impl EndBehavior {
  fn is_clear(&self) -> bool {
    *self == Self::Clear
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn length_is_every_cycle() {
    assert_eq!(Timing::new(0.5, Cycle::Once).length(), Some(0.5));
    assert_eq!(Timing::new(0.5, Cycle::Times(4)).length(), Some(2.0));
    assert_eq!(Timing::new(0.5, Cycle::Forever).length(), None);
  }

  #[test]
  fn a_scene_with_a_tempo_plays_as_much_faster_as_the_music_is() {
    let at_120 = Timing::new(2.0, Cycle::Once).tempo(120.0);
    assert_eq!(at_120.speed_with_music(Some(150.0)), 1.25);
    assert_eq!(at_120.speed_with_music(Some(60.0)), 0.5);
    assert_eq!(at_120.speed_with_music(None), 1.0);
    assert_eq!(Timing::new(2.0, Cycle::Once).speed_with_music(Some(150.0)), 1.0);
  }

  #[test]
  fn a_tempo_has_to_be_more_than_zero() {
    assert!(Timing::new(1.0, Cycle::Once).tempo(128.0).check().is_ok());
    for tempo in [0.0, -1.0, f32::NAN] {
      assert_eq!(
        Timing::new(1.0, Cycle::Once).tempo(tempo).check(),
        Err(SceneError::NoTempo)
      );
    }
  }

  #[test]
  fn one_aligned_to_beats_is_where_the_music_is_in_a_cycle() {
    // 2 bars of 4 beats at 120: a cycle is 8 beats, 4 seconds
    let aligned = Timing::new(4.0, Cycle::Forever).tempo(120.0).aligned_to_beats();
    assert_eq!(aligned.aligned_time(0.0), Some(0.0));
    assert_eq!(aligned.aligned_time(3.0), Some(1.5));
    assert_eq!(aligned.aligned_time(19.0), Some(1.5), "two cycles and 3 beats on");
    assert_eq!(aligned.aligned_time(-1.0), Some(3.5), "a beat before the first");
    assert_eq!(Timing::new(4.0, Cycle::Forever).tempo(120.0).aligned_time(3.0), None);
    assert_eq!(
      Timing::new(4.0, Cycle::Once).tempo(120.0).aligned_to_beats().aligned_time(3.0),
      None,
      "one that plays once starts straight away"
    );
  }

  #[test]
  fn one_aligned_to_beats_needs_a_tempo() {
    assert_eq!(
      Timing::new(4.0, Cycle::Forever).aligned_to_beats().check(),
      Err(SceneError::AlignedWithoutTempo)
    );
    assert!(Timing::new(4.0, Cycle::Forever).tempo(120.0).aligned_to_beats().check().is_ok());
  }

  #[test]
  fn a_tempo_reads_and_writes_as_ron() {
    let timing = Timing::new(2.0, Cycle::Forever).tempo(128.0);
    let written = ron::to_string(&timing).unwrap();
    assert!(!written.contains("aligned_to_beats"), "{written}");
    assert_eq!(ron::from_str::<Timing>(&written).unwrap(), timing);
    let aligned = timing.aligned_to_beats();
    assert_eq!(ron::from_str::<Timing>(&ron::to_string(&aligned).unwrap()).unwrap(), aligned);
    let old: Timing = ron::from_str("(duration: 2.0, cycle: Forever)").unwrap();
    assert_eq!(old.tempo, None);
    assert!(!old.aligned_to_beats);
  }
}
