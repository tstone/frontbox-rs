use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use frontbox_core::prelude::*;
use frontbox_gfx::scene::{HeardMusic, MusicTime, SoundAnalysis};

/// Where the music being heard is, for scenes that keep time with it. The `SoundSystem` sets it whenever music starts,
/// pauses, or stops, rather than each tick: anything that needs the music's place at a moment works it out with
/// [`time`](Self::time), from where a track was at an instant and how long it's played since.
///
/// The [`SceneSystem`](crate::SceneSystem) gives each playback the music's time each tick, so a modulator synced to
/// beats keeps time with what's heard.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq)]
pub struct MusicClock {
  /// Each track heard or about to be, oldest first: usually one, and two through a crossfade from one to the next
  pub tracks: Vec<ClockedTrack>,
}

impl MusicClock {
  /// Where the music is at `now`: the newest track that's being followed by then, and every track heard. `None` while
  /// there's none to follow.
  pub fn time(&self, now: Instant) -> Option<MusicTime> {
    let followed = self.tracks.iter().rev().find(|track| track.is_followed(now))?;
    Some(MusicTime {
      track: followed.track.clone(),
      position: followed.position_at(now),
      bpm: followed.bpm,
      first_beat: followed.first_beat,
      heard: self
        .tracks
        .iter()
        .filter_map(|track| {
          let volume = track.volume_at(now);
          (volume > 0.0).then(|| HeardMusic {
            position: track.position_at(now),
            volume,
            analysis: track.analysis.as_ref().map(|analysis| analysis.0.clone()),
          })
        })
        .collect(),
    })
  }

  /// With every instant `by` later, for speakers that take that long to play what they're sent
  pub fn delayed(&self, by: Duration) -> Self {
    Self {
      tracks: self
        .tracks
        .iter()
        .map(|track| ClockedTrack {
          at: track.at + by,
          followed_from: track.followed_from + by,
          followed_until: track.followed_until.map(|until| until + by),
          ..track.clone()
        })
        .collect(),
    }
  }
}

/// A music track being heard: where it was at an instant, how it loops from there, and how it fades in and out
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct ClockedTrack {
  /// Its name as music, such as `music/district.mp3`
  pub track: String,
  /// Seconds into the track at `at`
  pub position: f64,
  /// When the track was, or will be, at `position`
  #[serde(skip)]
  pub at: Instant,
  /// Seconds into the track where its loop goes back to, and where it goes back from
  pub loop_start: f64,
  pub loop_end: f64,
  /// Beats a minute, and seconds into the track where the first lands, from its track file
  pub bpm: Option<f64>,
  pub first_beat: f64,
  /// When it's the track to follow. Through a crossfade into it, that's halfway, once it's the louder of the two.
  #[serde(skip)]
  pub followed_from: Instant,
  /// When it's no longer heard, once it's faded out. `None` while it plays on.
  #[serde(skip)]
  pub followed_until: Option<Instant>,
  /// How long it takes to fade in, from `at`
  #[serde(skip)]
  pub fade_in: Duration,
  /// How long it takes to fade out, up to `followed_until`
  #[serde(skip)]
  pub fade_out: Duration,
  /// Its analysis, for following its loudness. `None` for one that hasn't been analyzed, or whose analysis is out of
  /// date.
  #[serde(skip)]
  pub analysis: Option<LoadedAnalysis>,
}

impl ClockedTrack {
  pub fn is_followed(&self, now: Instant) -> bool {
    self.followed_from <= now && self.followed_until.is_none_or(|until| now < until)
  }

  /// Where it is at `now`, in seconds into the track: as far past `position` as `now` is past `at`, going back to its
  /// loop start each time it reaches its loop end
  pub fn position_at(&self, now: Instant) -> f64 {
    let position = self.position + seconds_between(self.at, now);
    let length = self.loop_end - self.loop_start;
    match position < self.loop_end || length <= 0.0 {
      true => position,
      false => self.loop_start + (position - self.loop_end) % length,
    }
  }

  /// How loud it is at `now`, from 0 to 1, as its fades have it: rising from `at` over its fade in, and falling over
  /// its fade out up to when it's no longer heard
  pub fn volume_at(&self, now: Instant) -> f32 {
    let faded = |since: f64, over: Duration| match over.is_zero() {
      true => (since >= 0.0) as u8 as f32,
      false => (since / over.as_secs_f64()).clamp(0.0, 1.0) as f32,
    };
    let fading_in = faded(seconds_between(self.at, now), self.fade_in);
    let fading_out = self
      .followed_until
      .map_or(1.0, |until| faded(seconds_between(now, until), self.fade_out));
    fading_in * fading_out
  }
}

/// Seconds from `from` to `to`, negative for one before the other
fn seconds_between(from: Instant, to: Instant) -> f64 {
  match to.checked_duration_since(from) {
    Some(since) => since.as_secs_f64(),
    None => -from.duration_since(to).as_secs_f64(),
  }
}

/// A music track's analysis, as loaded when it started. Two are the same when they're the same one loaded, rather than
/// two with the same contents, as an analysis is many values long.
#[derive(Clone)]
pub struct LoadedAnalysis(pub Arc<SoundAnalysis>);

impl PartialEq for LoadedAnalysis {
  fn eq(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.0, &other.0)
  }
}

impl fmt::Debug for LoadedAnalysis {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("LoadedAnalysis")
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn seconds(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds)
  }

  /// A track looping from 10 to 30 seconds in, at `position` at `at`, followed from then on
  fn track(name: &str, position: f64, at: Instant) -> ClockedTrack {
    ClockedTrack {
      track: name.into(),
      position,
      at,
      loop_start: 10.0,
      loop_end: 30.0,
      bpm: Some(120.0),
      first_beat: 0.0,
      followed_from: at,
      followed_until: None,
      fade_in: Duration::ZERO,
      fade_out: Duration::ZERO,
      analysis: None,
    }
  }

  fn position(clock: &MusicClock, now: Instant) -> Option<f64> {
    clock.time(now).map(|time| time.position)
  }

  #[test]
  fn a_track_moves_on_from_where_it_was_and_goes_round_its_loop() {
    let start = Instant::now();
    let clock = MusicClock {
      tracks: vec![track("a", 5.0, start)],
    };
    assert_eq!(position(&clock, start), Some(5.0));
    assert_eq!(position(&clock, start + seconds(2.5)), Some(7.5));
    // 5 seconds before the loop end, then 7 past it
    assert_eq!(position(&clock, start + seconds(32.0)), Some(17.0));
    // and round again
    assert_eq!(position(&clock, start + seconds(52.0)), Some(17.0));
  }

  #[test]
  fn there_is_no_music_before_a_track_starts_or_once_it_has_faded_out() {
    let start = Instant::now();
    let mut clock = MusicClock {
      tracks: vec![track("a", 0.0, start + seconds(0.05))],
    };
    assert_eq!(position(&clock, start), None);
    clock.tracks[0].followed_until = Some(start + seconds(1.0));
    assert!(position(&clock, start + seconds(0.5)).is_some());
    assert_eq!(position(&clock, start + seconds(1.0)), None);
    assert_eq!(MusicClock::default().time(start), None);
  }

  #[test]
  fn through_a_crossfade_the_incoming_track_is_followed_from_halfway() {
    let start = Instant::now();
    let mut outgoing = track("a", 20.0, start);
    outgoing.followed_until = Some(start + seconds(2.0));
    let incoming = ClockedTrack {
      followed_from: start + seconds(1.0),
      ..track("b", 0.0, start)
    };
    let clock = MusicClock {
      tracks: vec![outgoing, incoming],
    };
    let followed = |at: f64| clock.time(start + seconds(at)).unwrap().track;
    assert_eq!(followed(0.5), "a");
    assert_eq!(followed(1.0), "b");
    assert_eq!(clock.time(start + seconds(1.5)).unwrap().position, 1.5);
  }

  #[test]
  fn each_track_is_heard_as_loud_as_its_fades_have_it() {
    let start = Instant::now();
    let mut outgoing = track("a", 20.0, start);
    outgoing.followed_until = Some(start + seconds(2.0));
    outgoing.fade_out = seconds(2.0);
    let incoming = ClockedTrack {
      followed_from: start + seconds(1.0),
      fade_in: seconds(2.0),
      ..track("b", 0.0, start)
    };
    let clock = MusicClock {
      tracks: vec![outgoing, incoming],
    };
    let volumes = |at: f64| -> Vec<f32> {
      let time = clock.time(start + seconds(at)).unwrap();
      time.heard.iter().map(|heard| (heard.volume * 100.0).round() / 100.0).collect()
    };
    assert_eq!(volumes(0.0), [1.0], "only the outgoing one, before the incoming one rises");
    assert_eq!(volumes(0.5), [0.75, 0.25]);
    assert_eq!(volumes(1.0), [0.5, 0.5]);
    // once the outgoing one has faded out, the incoming one is all that's heard
    assert_eq!(volumes(2.5), [1.0]);
  }

  #[test]
  fn a_delayed_clock_is_heard_later() {
    let start = Instant::now();
    let clock = MusicClock {
      tracks: vec![track("a", 0.0, start)],
    }
    .delayed(seconds(0.1));
    assert_eq!(position(&clock, start + seconds(0.05)), None);
    let at = clock.time(start + seconds(1.1)).unwrap().position;
    assert!((at - 1.0).abs() < 1e-9, "{at}");
  }
}
