use frontbox_core::prelude::*;
use kira::clock::{ClockHandle, ClockTime};
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::TrackHandle;
use kira::{Decibels, Easing, PlaySoundError, StartTime, Tween};

use crate::Track;

/// How far ahead of the audio clock a track's first pass is scheduled, so every pass is timed on the clock rather than
/// from whenever the command reaches the audio thread
const START_LEAD: f64 = 0.05;
/// The easing on each side of a crossfade. Kira fades in decibels, so these keep the two passes' combined power within
/// about 1dB of constant, where an unshaped fade dips in the middle.
const FADE_IN_EASING: Easing = Easing::OutPowi(4);
const FADE_OUT_EASING: Easing = Easing::InPowi(4);

/// A music track that plays over and over until it's stopped, from its loop end back to its loop start ([`Track`]),
/// which are its start and end without them. What's before the loop start plays only the first time, and what's after
/// the loop end not at all.
///
/// Without a crossfade it loops with no gap. With one, each pass is a separate sound: the next starts `crossfade` before
/// the loop start while the one before plays its last `crossfade` up to the loop end, and they crossfade, meeting at the
/// loop point. A loop start less than `crossfade` in has nothing before it to fade in over, so the next pass starts at
/// the beginning and the loop goes back to `crossfade` in.
pub(super) struct Music {
  /// The track's name in the app's resources
  name: String,
  sound: StaticSoundData,
  crossfade: f64,
  /// Seconds into the track
  loop_start: f64,
  /// Seconds into the track
  loop_end: f64,
  /// Where each pass after the first starts, in seconds into the track
  pass_from: f64,
  gain: Decibels,
  /// The pass that started most recently
  playing: Pass,
  /// The pass scheduled to crossfade in after `playing`
  next: Option<Pass>,
}

impl Music {
  /// Start playing `sound` from `from` seconds in, looping and turned up or down as `details` says, fading in by
  /// `fade_in` if given
  #[allow(clippy::too_many_arguments)]
  pub fn start(
    track: &mut TrackHandle,
    clock: &ClockHandle,
    name: &str,
    sound: StaticSoundData,
    details: &Track,
    crossfade: Duration,
    from: f64,
    fade_in: Option<Duration>,
  ) -> Result<Self, PlaySoundError<()>> {
    let length = sound.duration().as_secs_f64();
    let loop_end = details.loop_end.unwrap_or(length).min(length);
    let loop_start = details.loop_start.unwrap_or(0.0);
    let (loop_start, loop_end) = if loop_start < loop_end {
      (loop_start, loop_end)
    } else {
      log::warn!(
        target: "frontbox::sound",
        "🎵 '{name}' is shorter than its loop start, so it loops all of it"
      );
      (0.0, length)
    };
    // passes more than crossfade apart, so no more than two ever play at once
    let crossfade = crossfade.as_secs_f64().min((loop_end - loop_start) / 3.0);
    let pass_from = (loop_start - crossfade).max(0.0);
    // picked up partway into the last crossfade, there'd be too little left to fade out over
    let from = from.min(loop_end - crossfade);
    let gain = Decibels(details.gain.unwrap_or(0.0));
    let at = clock_seconds(clock) + START_LEAD;
    let mut data = sound
      .clone()
      .start_time(clock_time(clock, at))
      .start_position(from)
      .volume(gain);
    if crossfade == 0.0 {
      data = data.loop_region(loop_start..loop_end);
    }
    let handle = match fade_in.filter(|fade_in| !fade_in.is_zero()) {
      Some(fade_in) => play_fading_in(track, data, gain, clock_time(clock, at), fade_in)?,
      None => track.play(data)?,
    };

    let mut music = Self {
      name: name.to_string(),
      sound,
      crossfade,
      loop_start,
      loop_end,
      pass_from,
      gain,
      playing: Pass {
        handle,
        start: at,
        from,
      },
      next: None,
    };
    music.schedule_next(track, clock);
    Ok(music)
  }

  /// Move on to the next pass once it's started, and schedule the one after
  pub fn update(&mut self, track: &mut TrackHandle, clock: &ClockHandle) {
    if self
      .next
      .as_ref()
      .is_some_and(|next| clock_seconds(clock) >= next.start)
    {
      self.playing = self.next.take().unwrap();
      self.schedule_next(track, clock);
    }
  }

  /// Fade out every pass, including one waiting to start
  pub fn stop(&mut self, tween: Tween) {
    self.playing.handle.stop(tween);
    if let Some(next) = &mut self.next {
      next.handle.stop(tween);
    }
  }

  /// Fade out for a crossfade into other music
  pub fn crossfade_out(&mut self, duration: Duration) {
    self.stop(Tween {
      duration,
      easing: FADE_OUT_EASING,
      ..Default::default()
    });
  }

  /// How far into the track the latest pass is, in seconds. Read from the clock, which a lost device leaves where it
  /// stopped, so it says where the music was cut off.
  pub fn position(&self, clock: &ClockHandle) -> f64 {
    let now = clock_seconds(clock);
    let pass = match &self.next {
      Some(next) if now >= next.start => next,
      _ => &self.playing,
    };
    let position = pass.from + (now - pass.start).max(0.0);
    match position < self.loop_end {
      true => position,
      // a loop with no gap goes round within the one pass
      false => self.loop_start + (position - self.loop_end) % (self.loop_end - self.loop_start),
    }
  }

  /// Where the track is, in seconds into it, and how many seconds from now on the clock it's there: the start of the
  /// latest pass while that's still to come, or else where it is now
  pub fn place(&self, clock: &ClockHandle) -> (f64, f64) {
    let now = clock_seconds(clock);
    let pass = match &self.next {
      Some(next) if now >= next.start => next,
      _ => &self.playing,
    };
    match pass.start > now {
      true => (pass.from, pass.start - now),
      false => (self.position(clock), 0.0),
    }
  }

  /// Seconds into the track where its loop goes back to, and where it goes back from. With a crossfade longer than
  /// the loop start is in, it goes back to `crossfade` in, where the next pass has faded in.
  pub fn loop_region(&self) -> (f64, f64) {
    (self.pass_from + self.crossfade, self.loop_end)
  }

  /// Schedule the pass after the one playing to start as its last `crossfade` up to the loop end begins, and the
  /// playing one to fade out as it does
  fn schedule_next(&mut self, track: &mut TrackHandle, clock: &ClockHandle) {
    if self.crossfade == 0.0 {
      return;
    }
    let from = self.pass_from;
    let at = self.playing.start + self.loop_end - self.playing.from - self.crossfade;
    let fade = Duration::from_secs_f64(self.crossfade);
    let data = self
      .sound
      .clone()
      .start_time(clock_time(clock, at))
      .start_position(from);
    match play_fading_in(track, data, self.gain, clock_time(clock, at), fade) {
      Ok(handle) => {
        self.playing.handle.stop(Tween {
          start_time: clock_time(clock, at),
          duration: fade,
          easing: FADE_OUT_EASING,
        });
        self.next = Some(Pass {
          handle,
          start: at,
          from,
        });
      }
      Err(e) => log::error!(
        target: "frontbox::sound",
        "🎵 Failed to schedule the next pass of music '{}': {:?}",
        self.name,
        e
      ),
    }
  }
}

/// One play of the track
struct Pass {
  handle: StaticSoundHandle,
  /// When it starts, in seconds on the output's clock
  start: f64,
  /// How far into the track it starts, in seconds
  from: f64,
}

/// Play `data` silent, fading in to `gain` from `at` on the clock (a fade-in runs from when the sound is played, not
/// when it starts). The fade-in is on the sound's volume rather than kira's `fade_in_tween`: that shares a parameter with
/// `stop`, so the fade-out scheduled for the pass's end would replace the fade-in, leaving the pass silent.
fn play_fading_in(
  track: &mut TrackHandle,
  data: StaticSoundData,
  gain: Decibels,
  at: StartTime,
  fade: Duration,
) -> Result<StaticSoundHandle, PlaySoundError<()>> {
  let mut handle = track.play(data.volume(Decibels::SILENCE))?;
  handle.set_volume(
    gain,
    Tween {
      start_time: at,
      duration: fade,
      easing: FADE_IN_EASING,
    },
  );
  Ok(handle)
}

/// The output's clock ticks once a second, so its time in ticks is in seconds
fn clock_seconds(clock: &ClockHandle) -> f64 {
  let time = clock.time();
  time.ticks as f64 + time.fraction
}

fn clock_time(clock: &ClockHandle, seconds: f64) -> StartTime {
  StartTime::ClockTime(ClockTime::from_ticks_f64(clock.id(), seconds))
}

#[cfg(test)]
mod tests {
  use std::sync::{Arc, Mutex};

  use kira::backend::mock::{MockBackend, MockBackendSettings};
  use kira::clock::ClockSpeed;
  use kira::effect::{Effect, EffectBuilder};
  use kira::info::Info;
  use kira::track::TrackBuilder;
  use kira::{AudioManager, AudioManagerSettings, Frame};

  use super::*;

  const SAMPLE_RATE: u32 = 1000;

  /// Records the loudest sample of each buffer passing through the track
  struct Peaks(Arc<Mutex<Vec<f32>>>);

  impl EffectBuilder for Peaks {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
      (Box::new(self), ())
    }
  }

  impl Effect for Peaks {
    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
      let peak = input
        .iter()
        .map(|frame| frame.left.abs())
        .fold(0.0, f32::max);
      self.0.lock().unwrap().push(peak);
    }
  }

  struct Output {
    manager: AudioManager<MockBackend>,
    track: TrackHandle,
    clock: ClockHandle,
    peaks: Arc<Mutex<Vec<f32>>>,
  }

  impl Output {
    fn new() -> Self {
      let mut manager = AudioManager::<MockBackend>::new(AudioManagerSettings {
        backend_settings: MockBackendSettings {
          sample_rate: SAMPLE_RATE,
        },
        ..Default::default()
      })
      .unwrap();
      let peaks = Arc::new(Mutex::new(Vec::new()));
      let track = manager
        .add_sub_track(TrackBuilder::new().with_effect(Peaks(peaks.clone())))
        .unwrap();
      let mut clock = manager.add_clock(ClockSpeed::TicksPerSecond(1.0)).unwrap();
      clock.start();
      let mut output = Self {
        manager,
        track,
        clock,
        peaks,
      };
      // the clock starts on the audio thread
      output.render(None, 0.2);
      output
    }

    /// Render `seconds` of audio, updating `music` between buffers as the output does. Returns the loudest sample.
    fn render(&mut self, mut music: Option<&mut Music>, seconds: f64) -> f32 {
      self.peaks.lock().unwrap().clear();
      let buffers = (seconds * SAMPLE_RATE as f64 / 128.0).ceil() as usize;
      for _ in 0..buffers {
        let backend = self.manager.backend_mut();
        backend.on_start_processing();
        backend.process();
        if let Some(music) = music.as_deref_mut() {
          music.update(&mut self.track, &self.clock);
        }
      }
      self
        .peaks
        .lock()
        .unwrap()
        .iter()
        .copied()
        .fold(0.0, f32::max)
    }

    /// The quietest buffer in `seconds` of audio
    fn quietest(&mut self, music: &mut Music, seconds: f64) -> f32 {
      self.render(Some(music), seconds);
      self
        .peaks
        .lock()
        .unwrap()
        .iter()
        .copied()
        .fold(f32::MAX, f32::min)
    }

    fn start(&mut self, fade_in: Option<Duration>) -> Music {
      // three seconds at full volume
      self.start_sound(
        &[1.0, 1.0, 1.0],
        &Track::default(),
        Duration::from_millis(500),
        fade_in,
      )
    }

    /// Start a sound a second of each of `levels` long, each second as loud as its level
    fn start_sound(
      &mut self,
      levels: &[f32],
      details: &Track,
      crossfade: Duration,
      fade_in: Option<Duration>,
    ) -> Music {
      let frames: Vec<Frame> = levels
        .iter()
        .flat_map(|level| vec![Frame::from_mono(*level); SAMPLE_RATE as usize])
        .collect();
      let sound = StaticSoundData {
        sample_rate: SAMPLE_RATE,
        frames: frames.into(),
        settings: Default::default(),
        slice: None,
      };
      Music::start(
        &mut self.track,
        &self.clock,
        "music/test.wav",
        sound,
        details,
        crossfade,
        0.0,
        fade_in,
      )
      .unwrap()
    }
  }

  /// A second of intro at 0.3, a second of loop at 0.6, and a second of outro at 1.0, looped from 1 to 2 seconds
  const SECTIONS: [f32; 3] = [0.3, 0.6, 1.0];

  fn looped() -> Track {
    Track {
      loop_start: Some(1.0),
      loop_end: Some(2.0),
      ..Default::default()
    }
  }

  #[test]
  fn a_loop_with_no_gap_plays_its_intro_once_and_never_its_outro() {
    let mut output = Output::new();
    let mut music = output.start_sound(&SECTIONS, &looped(), Duration::ZERO, None);
    output.render(Some(&mut music), 1.2);
    assert!(output.quietest(&mut music, 4.0) > 0.55, "the loop, over and over");
    assert!(output.render(Some(&mut music), 4.0) < 0.65, "and never the outro");
    let position = music.position(&output.clock);
    assert!((1.0..2.0).contains(&position), "{position} is in the loop");
  }

  #[test]
  fn a_crossfaded_loop_never_plays_its_outro() {
    let mut output = Output::new();
    let mut music = output.start_sound(
      &SECTIONS,
      &looped(),
      Duration::from_millis(250),
      None,
    );
    // the intro just before the loop start covers each crossfade, so no more than 0.3 and 0.6 together
    assert!(output.render(Some(&mut music), 8.0) < 0.95);
    assert!(output.quietest(&mut music, 4.0) > 0.25, "and keeps playing");
    output.render(Some(&mut music), 0.1);
    let position = music.position(&output.clock);
    assert!((0.75..2.0).contains(&position), "{position} is in the loop or the lead into it");
  }

  #[test]
  fn a_tracks_gain_turns_it_up_or_down() {
    let mut output = Output::new();
    let quieter = Track {
      gain: Some(-6.0),
      ..Default::default()
    };
    let mut music = output.start_sound(&[1.0, 1.0, 1.0], &quieter, Duration::ZERO, None);
    let peak = output.render(Some(&mut music), 1.0);
    assert!((0.45..0.55).contains(&peak), "{peak} is about half");

    // and it fades in to it, not past it
    let mut faded = output.start_sound(
      &[1.0, 1.0, 1.0],
      &quieter,
      Duration::ZERO,
      Some(Duration::from_millis(200)),
    );
    music.stop(Tween::default());
    output.render(Some(&mut faded), 0.5);
    let peak = output.render(Some(&mut faded), 0.5);
    assert!((0.45..0.55).contains(&peak), "{peak} is about half");
  }

  #[test]
  fn a_loop_end_past_the_track_loops_to_its_end() {
    let mut output = Output::new();
    let past = Track {
      loop_end: Some(10.0),
      ..Default::default()
    };
    let mut music = output.start_sound(&[1.0, 1.0], &past, Duration::ZERO, None);
    assert!(output.quietest(&mut music, 5.0) > 0.95, "heard all the way round");
  }

  #[test]
  fn music_is_placed_where_it_starts_until_it_has_then_where_it_is() {
    let mut output = Output::new();
    let mut music = output.start_sound(&[1.0, 1.0, 1.0], &looped(), Duration::ZERO, None);
    let (position, ahead) = music.place(&output.clock);
    assert_eq!(position, 0.0);
    assert!(ahead > 0.0 && ahead <= START_LEAD, "starts {ahead}s from now");
    output.render(Some(&mut music), 0.5);
    let (position, ahead) = music.place(&output.clock);
    assert_eq!(ahead, 0.0);
    assert!((0.3..0.6).contains(&position), "{position} is about half a second in");
    assert_eq!(music.loop_region(), (1.0, 2.0));
  }

  #[test]
  fn music_crossfaded_into_is_heard_once_its_fade_in_is_over() {
    let mut output = Output::new();
    let mut music = output.start(Some(Duration::from_millis(500)));
    output.render(Some(&mut music), 0.7);
    assert!(output.quietest(&mut music, 1.0) > 0.9);
  }

  #[test]
  fn music_is_heard_through_each_loop() {
    let mut output = Output::new();
    let mut music = output.start(None);
    // through two loops, each pass back at full volume once the crossfade into it is over
    assert!(output.quietest(&mut music, 7.0) > 0.95);
  }
}
