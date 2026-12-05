/// A sound's tempo and where its first bar starts, as detected from the sound itself. It's a suggestion: detection can be
/// wrong, most often by finding half or twice the tempo, and is least sure of where the bars start.
///
/// The beats [stratum-dsp](https://docs.rs/stratum-dsp) finds are fitted with one straight grid, so the tempo and the
/// grid's place come from all of them rather than any one beat. The first beat is the first downbeat it finds, moved
/// onto that grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectedTempo {
  /// Beats a minute
  pub bpm: f32,
  /// Seconds into the sound where the first bar starts, which beats are counted from
  pub first_beat: f32,
  /// How well the grid fits the sound, from 0 to 1: steady beats landing on what's heard. A detection under about 0.3 is
  /// worth checking by ear.
  pub confidence: f32,
}

impl DetectedTempo {
  /// The tempo of a sound, given as one channel of samples, `rate` a second. `None` for one without a steady beat.
  pub(crate) fn detect(samples: &[f32], rate: u32) -> Option<Self> {
    let found = stratum_dsp::analyze_bpm(samples, rate, &stratum_dsp::AnalysisConfig::default()).ok()?;
    let beats = &found.beat_grid.beats;
    if !(found.bpm.is_finite() && found.bpm > 0.0) || beats.len() < MIN_BEATS {
      return None;
    }
    let (period, phase) = fit_grid(beats, 60.0 / found.bpm);
    let downbeat = found.beat_grid.downbeats.first().copied().unwrap_or(beats[0]);
    let mut first_beat = phase + ((downbeat - phase) / period).round() * period;
    // a bar later, for one moved onto the grid before the start
    while first_beat < 0.0 {
      first_beat += period * BEATS_PER_BAR;
    }
    Some(Self {
      bpm: 60.0 / period,
      first_beat,
      confidence: found.grid_stability.clamp(0.0, 1.0),
    })
  }
}

/// The fewest beats a grid is fitted through
const MIN_BEATS: usize = 4;

/// The beats a bar is counted in, as a scene and a track's first beat count them
const BEATS_PER_BAR: f32 = 4.0;

/// The straight grid nearest `beats`, in seconds: the length of its beats, and where one of them is. Each beat is
/// numbered by how many of `period`, a first guess at a beat's length, it is from the beat before, so one that's
/// missed leaves a gap rather than throwing the count off, and a guess that's a little out doesn't add up to a
/// miscount by the end of a long sound. A least-squares line through them then gives both.
fn fit_grid(beats: &[f32], period: f32) -> (f32, f32) {
  let first = beats[0];
  let mut number = 0.0;
  let mut last = first;
  let points: Vec<(f64, f64)> = beats
    .iter()
    .map(|beat| {
      number += f64::from(((beat - last) / period).round());
      last = *beat;
      (number, f64::from(*beat))
    })
    .collect();
  let count = points.len() as f64;
  let mean_x = points.iter().map(|(x, _)| x).sum::<f64>() / count;
  let mean_y = points.iter().map(|(_, y)| y).sum::<f64>() / count;
  let spread = points.iter().map(|(x, _)| (x - mean_x).powi(2)).sum::<f64>();
  if spread == 0.0 {
    return (period, first);
  }
  let slope = points
    .iter()
    .map(|(x, y)| (x - mean_x) * (y - mean_y))
    .sum::<f64>()
    / spread;
  (slope as f32, (mean_y - slope * mean_x) as f32)
}

#[cfg(test)]
mod tests {
  use super::*;

  const RATE: u32 = 22_050;

  /// `seconds` of a kick every beat at `bpm`, the first `offset` seconds in, with a quieter hat between each
  fn kicks(bpm: f32, offset: f32, seconds: f32) -> Vec<f32> {
    let mut samples = vec![0.0; (seconds * RATE as f32) as usize];
    let beat = 60.0 / bpm;
    let mut hit = |at: f32, hz: f32, loudness: f32, decay: f32| {
      let start = (at * RATE as f32) as usize;
      for index in 0..(RATE as usize / 5) {
        let Some(sample) = samples.get_mut(start + index) else { break };
        let t = index as f32 / RATE as f32;
        *sample += (t * hz * std::f32::consts::TAU).sin() * loudness * (-t * decay).exp();
      }
    };
    let mut at = offset;
    while at < seconds {
      hit(at, 60.0, 0.8, 18.0);
      hit(at + beat / 2.0, 7000.0, 0.15, 60.0);
      at += beat;
    }
    samples
  }

  #[test]
  fn it_finds_the_tempo_and_a_first_beat_on_the_beat() {
    let detected = DetectedTempo::detect(&kicks(120.0, 0.75, 40.0), RATE).unwrap();
    assert!((detected.bpm - 120.0).abs() < 0.5, "{detected:?}");
    // on one of the kicks, whichever it takes the bars to start on
    let beat = 0.5;
    let off = ((detected.first_beat - 0.75) / beat - ((detected.first_beat - 0.75) / beat).round()).abs() * beat;
    assert!(off < 0.02, "{detected:?} is {off}s off the beat");
    assert!(detected.first_beat >= 0.0);
  }

  #[test]
  fn silence_has_no_tempo() {
    assert_eq!(DetectedTempo::detect(&vec![0.0; RATE as usize * 10], RATE), None);
  }

  #[test]
  fn a_grid_is_fitted_through_every_beat_found() {
    // beats every 0.5s from 1.0, a little early and late, with one missed
    let beats = [1.0, 1.51, 1.99, 3.0, 3.49, 4.01];
    let (period, phase) = fit_grid(&beats, 0.5);
    assert!((period - 0.5).abs() < 0.005, "{period}");
    assert!((phase - 1.0).abs() < 0.01, "{phase}");
  }

  #[test]
  fn a_first_guess_thats_a_little_out_doesnt_miscount_a_long_sound() {
    // 400 beats at 0.5s, guessed at 1% long: counted from the first, the guess is a whole beat out by the 100th
    let beats: Vec<f32> = (0..400).map(|beat| 1.0 + beat as f32 * 0.5).collect();
    let (period, phase) = fit_grid(&beats, 0.505);
    assert!((period - 0.5).abs() < 1e-4, "{period}");
    assert!((phase - 1.0).abs() < 1e-3, "{phase}");
  }
}
