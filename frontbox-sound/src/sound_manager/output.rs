use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use cpal::StreamError;
use frontbox_core::prelude::*;
use frontbox_gfx::scene::SoundAnalysis;
use frontbox_scene::{ClockedTrack, LoadedAnalysis, MusicClock, PlaybackId};
use kira::clock::{ClockHandle, ClockSpeed};
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, Decibels, ResourceLimitReached, StartTime, Tween};

use super::music::Music;
use super::sound_manager_message::{MusicTrack, SceneSound, Sfx, Volumes};
use crate::SoundKey;
use crate::callout::CalloutRequest;

/// How far the music drops while a callout plays
const CALLOUT_DUCK_DB: f32 = -12.0;
/// How long a sound cut off before its end takes to fade out, or one started partway in to fade in, as starting or
/// stopping one at once clicks
const CUT_FADE: Duration = Duration::from_millis(15);
/// How long a scene sound layer's volume takes to change when it's asked to change straight away, as a jump clicks
const VOLUME_JUMP: Duration = Duration::from_millis(5);
/// How far the music clock can drift from the audio clock before it's put right. The audio clock only moves on each
/// time the driver asks for audio, every few milliseconds, so less than that is how it reads rather than drift.
const MUSIC_DRIFT: Duration = Duration::from_millis(15);
/// Kira hears from the audio driver every few milliseconds while the stream runs. This long without hearing from it means
/// the stream has died, whether or not it reported an error.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(1);
/// How cpal describes ALSA's poll reporting an error on the stream
const ALSA_POLL_ERROR: &str = "POLLERR";

/// An open audio device, and everything on it. All of it goes when the device does.
pub(super) struct Output {
  manager: AudioManager,
  /// Every sound that isn't music or a callout, at the operator's SFX volume
  sfx_track: TrackHandle,
  /// At the operator's music volume, holding `music_track`
  music_volume_track: TrackHandle,
  /// Where music plays, ducked under callouts. It's inside `music_volume_track`, so ducking is relative to the
  /// operator's music volume.
  music_track: TrackHandle,
  /// At the operator's callout volume
  callout_track: TrackHandle,
  /// Times music passes, so each loop starts on the audio thread's clock rather than on a tick
  clock: ClockHandle,
  active_music: Option<Music>,
  /// Where the music being heard is, which the game follows to keep scenes in time with it
  music_clock: MusicClock,
  /// The sounds each scene playback is still playing or about to, to change their volume and cut them off if it's
  /// stopped
  playback_sfx: HashMap<PlaybackId, Vec<SceneSfx>>,
  /// Scene sound layers whose volume is moving through points in time
  volume_moves: HashMap<SceneSound, VolumeMove>,
  /// Sounds that aren't a scene's that follow a volume of their own while they play, as the console previews a scene's
  volume_moves_sfx: Vec<(StaticSoundHandle, VolumeMove)>,
  /// The line being said. The [`SoundManager`](super::SoundManager) moves through its queue with this.
  pub active_callout: Option<ActiveCallout>,
  /// The music is turned down under a voice
  ducked: bool,
  /// When kira last heard from the audio driver
  last_heartbeat: Instant,
}

impl Output {
  /// An output playing at the operator's `volumes`
  pub fn new(
    mut manager: AudioManager,
    volumes: Volumes,
    now: Instant,
  ) -> Result<Self, ResourceLimitReached> {
    manager
      .main_track()
      .set_volume(volume_decibels(volumes.all), Tween::default());
    let sfx_track =
      manager.add_sub_track(TrackBuilder::default().volume(volume_decibels(volumes.sfx)))?;
    let mut music_volume_track =
      manager.add_sub_track(TrackBuilder::default().volume(volume_decibels(volumes.music)))?;
    let music_track = music_volume_track.add_sub_track(TrackBuilder::default())?;
    let callout_track =
      manager.add_sub_track(TrackBuilder::default().volume(volume_decibels(volumes.callouts)))?;
    let mut clock = manager.add_clock(ClockSpeed::TicksPerSecond(1.0))?;
    clock.start();
    Ok(Self {
      manager,
      sfx_track,
      music_volume_track,
      music_track,
      callout_track,
      clock,
      active_music: None,
      music_clock: MusicClock::default(),
      playback_sfx: HashMap::new(),
      volume_moves: HashMap::new(),
      volume_moves_sfx: Vec::new(),
      active_callout: None,
      ducked: false,
      last_heartbeat: now,
    })
  }

  /// Whether the stream is still playing, and why not if it isn't
  pub fn check_health(&mut self, now: Instant) -> Result<(), String> {
    let backend = self.manager.backend_mut();
    while let Some(error) = backend.pop_error() {
      match error {
        // kira restarts the stream itself on these, but on the system default device rather than the one chosen, and
        // panics its stream thread if that fails. Opening the output again is the only way to be sure of it.
        StreamError::DeviceNotAvailable | StreamError::StreamInvalidated => {
          return Err(error.to_string());
        }
        StreamError::BufferUnderrun => {
          log::trace!(target: "frontbox::sound", "Audio buffer underrun")
        }
        // ALSA reports a device that's gone as POLLERR, and cpal keeps polling it rather than recovering, so the stream
        // won't play again
        StreamError::BackendSpecific { ref err } if err.description.contains(ALSA_POLL_ERROR) => {
          return Err(error.to_string());
        }
        StreamError::BackendSpecific { .. } => {
          log::warn!(target: "frontbox::sound", "Audio stream error: {}", error)
        }
      }
    }

    // kira reports its CPU use each time the driver asks it for audio, which makes it a heartbeat for the stream
    while backend.pop_cpu_usage().is_some() {
      self.last_heartbeat = now;
    }
    let silent_for = now.duration_since(self.last_heartbeat);
    if silent_for >= HEARTBEAT_TIMEOUT {
      return Err(format!("no audio asked for in {:?}", silent_for));
    }
    Ok(())
  }

  /// Play `sfx`, after its delay on the audio clock. One a scene plays is kept track of until it ends, for
  /// [`set_scene_sound_volume`](Self::set_scene_sound_volume) and [`stop_playback_sfx`](Self::stop_playback_sfx).
  pub fn play_sfx(&mut self, sfx: &Sfx, sound: StaticSoundData, now: Instant) {
    log::debug!(target: "frontbox::sound", "🔊 Playing SFX '{}'", sfx.key);
    let mut sound = sound.volume(amplitude_to_db(sfx.volume));
    if !sfx.skip.is_zero() {
      // starting partway in clicks as stopping early does
      sound = sound
        .start_position(sfx.skip.as_secs_f64())
        .fade_in_tween(Tween {
          duration: CUT_FADE,
          ..Default::default()
        });
    }
    if !sfx.delay.is_zero() {
      sound = sound.start_time(StartTime::Delayed(sfx.delay));
    }
    let track = match sfx.callout {
      true => &mut self.callout_track,
      false => &mut self.sfx_track,
    };
    match track.play(sound) {
      Ok(mut handle) => {
        if let Some(length) = sfx.length {
          let fade = CUT_FADE.min(length);
          handle.stop(Tween {
            start_time: StartTime::Delayed(sfx.delay + length - fade),
            duration: fade,
            ..Default::default()
          });
        }
        if let Some(SceneSound { playback, layer }) = sfx.scene {
          self.playback_sfx.entry(playback).or_default().push(SceneSfx {
            layer,
            handle,
            starts: now + sfx.delay,
            callout: sfx.callout,
          });
        } else if !sfx.volumes.is_empty() {
          let points: Vec<_> = sfx
            .volumes
            .iter()
            .map(|(after, volume)| (sfx.delay + *after, *volume))
            .collect();
          self.volume_moves_sfx.push((handle, VolumeMove::new(&points, now)));
          self.move_volumes(now);
        }
      }
      Err(e) => log::error!(target: "frontbox::sound", "Failed to play SFX '{}': {:?}", sfx.key, e),
    }
  }

  /// Moves the volume of the sounds a scene's sound layer is playing through `points`, each a volume where 1.0 is as
  /// recorded at a time from `now`, in place of the points it had. [`move_volumes`](Self::move_volumes) moves them
  /// along.
  pub fn set_scene_sound_volume(&mut self, scene: SceneSound, points: &[(Duration, f32)], now: Instant) {
    self.volume_moves.insert(scene, VolumeMove::new(points, now));
    self.move_volumes(now);
  }

  /// Has each sound whose volume is moving through points head for its next point, and hold the last once it's
  /// passed. Returns when there's next something to do.
  pub fn move_volumes(&mut self, now: Instant) -> Option<Instant> {
    let mut next = None::<Instant>;
    let mut wake_at = |at: Option<Instant>| {
      if let Some(at) = at {
        next = Some(next.map_or(at, |next| next.min(at)));
      }
      at.is_some()
    };
    let playback_sfx = &mut self.playback_sfx;
    self.volume_moves.retain(|scene, moving| {
      let (heading, at) = moving.move_on(now);
      if let Some(tween) = heading
        && let Some(sounds) = playback_sfx.get_mut(&scene.playback)
      {
        for sound in sounds.iter_mut().filter(|sound| sound.layer == scene.layer) {
          sound.handle.set_volume(tween.0, tween.1);
        }
      }
      wake_at(at)
    });
    self.volume_moves_sfx.retain_mut(|(handle, moving)| {
      let (heading, at) = moving.move_on(now);
      if let Some((volume, tween)) = heading {
        handle.set_volume(volume, tween);
      }
      wake_at(at) && handle.state() != PlaybackState::Stopped
    });
    next
  }

  /// Fade out the sounds a scene playback is still playing, and drop those it hasn't started
  pub fn stop_playback_sfx(&mut self, playback: PlaybackId) {
    self.volume_moves.retain(|scene, _| scene.playback != playback);
    let Some(sounds) = self.playback_sfx.remove(&playback) else {
      return;
    };
    log::debug!(target: "frontbox::sound", "🔊 Cutting off the sounds of {:?}", playback);
    for mut sound in sounds {
      sound.handle.stop(Tween {
        duration: CUT_FADE,
        ..Default::default()
      });
    }
  }

  /// Drop the sounds a scene playback was about to play that haven't started by `now`
  pub fn cancel_pending_sfx(&mut self, playback: PlaybackId, now: Instant) {
    let Some(sounds) = self.playback_sfx.get_mut(&playback) else {
      return;
    };
    sounds.retain_mut(|sound| {
      let pending = sound.starts > now;
      if pending {
        sound.handle.stop(Tween::default());
      }
      !pending
    });
  }

  /// Let go of the scene sounds that have ended
  pub fn forget_ended_sfx(&mut self) {
    self.playback_sfx.retain(|_, sounds| {
      sounds.retain(|sound| sound.handle.state() != PlaybackState::Stopped);
      !sounds.is_empty()
    });
  }

  /// Start a line, with its lead-in unless it follows on from a line that already had it. Returns what says when the
  /// line is over, and how long from now the line itself starts, after the lead-in. A line said by a scene only has its
  /// lead-in played here.
  pub fn start_callout(
    &mut self,
    sounds: &HashMap<SoundKey, StaticSoundData>,
    request: &CalloutRequest,
    follows_on: bool,
  ) -> Option<(LineEnd, Duration)> {
    let sound = match &request.scene {
      Some(_) => None,
      None => match sounds.get(request.key()).cloned() {
        Some(sound) => Some(sound),
        None => {
          log::error!(target: "frontbox::sound", "🗣️ Callout with key '{}' not found", request.key());
          return None;
        }
      },
    };

    // each sound is scheduled on the audio clock, as waiting for a tick to start it would leave a gap of up to 100ms
    let mut delay = Duration::ZERO;
    let lead_in = request
      .lead_in_key()
      .filter(|_| !follows_on)
      .and_then(|key| sounds.get(key))
      .cloned();
    if let Some(lead_in) = lead_in {
      delay = lead_in.duration();
      if let Err(e) = self.callout_track.play(lead_in) {
        log::error!(target: "frontbox::sound", "Failed to play callout lead-in: {:?}", e);
      }
    }
    let Some(sound) = sound else {
      return Some((LineEnd::Scene, delay));
    };
    let starts = delay;
    let mut line = vec![sound];
    for key in request.then_keys() {
      match sounds.get(*key) {
        Some(sound) => line.push(sound.clone()),
        None => {
          log::error!(target: "frontbox::sound", "🗣️ Callout with key '{}' not found, in line '{}'", key, request.key())
        }
      }
    }

    let mut last = None;
    for sound in line {
      let duration = sound.duration();
      match self
        .callout_track
        .play(sound.start_time(StartTime::Delayed(delay)))
      {
        Ok(handle) => last = Some(handle),
        Err(e) => {
          log::error!(target: "frontbox::sound", "Failed to play callout sound: {:?}", e)
        }
      }
      delay += duration;
    }
    Some((LineEnd::Sound(last?), starts))
  }

  /// Play at the operator's `volumes`
  pub fn set_volumes(&mut self, volumes: Volumes) {
    self
      .manager
      .main_track()
      .set_volume(volume_decibels(volumes.all), Tween::default());
    self
      .sfx_track
      .set_volume(volume_decibels(volumes.sfx), Tween::default());
    self
      .music_volume_track
      .set_volume(volume_decibels(volumes.music), Tween::default());
    self
      .callout_track
      .set_volume(volume_decibels(volumes.callouts), Tween::default());
  }

  /// Crossfade into `track` from `from` seconds in, looping it until it's stopped. The crossfade is also used between
  /// each loop. Returns whether it plays.
  pub fn start_music(&mut self, track: &MusicTrack, crossfade: Duration, from: f64) -> bool {
    let (sound, analysis) = match track.load() {
      Ok(loaded) => loaded,
      Err(e) => {
        log::error!(target: "frontbox::sound", "🎵 Failed to load music '{}': {}", track.name, e);
        return false;
      }
    };
    // crossfade from music playing, or fade in briefly when picked up partway in, as starting there would click
    let fade_in = match (&self.active_music, from > 0.0) {
      (Some(_), _) => Some(crossfade),
      (None, true) => Some(CUT_FADE),
      (None, false) => None,
    };
    match Music::start(
      &mut self.music_track,
      &self.clock,
      &track.name,
      sound,
      &track.details,
      crossfade,
      from,
      fade_in,
    ) {
      Ok(music) => {
        log::info!(target: "frontbox::sound", "🎵 Playing music '{}'", track.name);
        self.clock_started(&music, track, crossfade, fade_in.unwrap_or_default(), analysis);
        if let Some(mut old_music) = self.active_music.replace(music) {
          old_music.crossfade_out(crossfade);
        }
        true
      }
      Err(e) => {
        log::error!(target: "frontbox::sound", "🎵 Failed to play music '{}': {:?}", track.name, e);
        false
      }
    }
  }

  /// Fade out the music. Returns whether there was any to stop.
  pub fn stop_music(&mut self, fade: Duration) -> bool {
    let Some(mut music) = self.active_music.take() else {
      return false;
    };
    music.stop(Tween {
      duration: fade,
      ..Default::default()
    });
    let until = Instant::now() + fade;
    for track in &mut self.music_clock.tracks {
      if track.heard_until.is_none() {
        track.heard_until = Some(until);
        track.fade_out = fade;
      }
    }
    true
  }

  /// Where the music being heard is
  pub fn music_clock(&self) -> &MusicClock {
    &self.music_clock
  }

  /// Puts the music clock right if the audio clock has drifted from the computer's by more than [`MUSIC_DRIFT`], as
  /// the two keep slightly different time, and a track that loops forever would drift from what's heard
  pub fn correct_music_clock(&mut self, now: Instant) {
    let (Some(music), Some(clocked)) = (&self.active_music, self.music_clock.tracks.last_mut())
    else {
      return;
    };
    let (position, ahead) = music.place(&self.clock);
    if ahead > 0.0 || clocked.heard_until.is_some() {
      return;
    }
    let length = clocked.loop_end - clocked.loop_start;
    let mut drift = position - clocked.position_at(now);
    // either side of the loop point, they can be a loop apart and still agree
    if length > 0.0 {
      drift -= (drift / length).round() * length;
    }
    if drift.abs() > MUSIC_DRIFT.as_secs_f64() {
      clocked.position = position;
      clocked.at = now;
    }
  }

  /// Adds music that just started to the music clock, from where it starts. Music it crossfades from is followed until
  /// halfway through the crossfade, once the new music is the louder of the two.
  fn clock_started(
    &mut self,
    music: &Music,
    track: &MusicTrack,
    crossfade: Duration,
    fade_in: Duration,
    analysis: Option<Arc<SoundAnalysis>>,
  ) {
    let now = Instant::now();
    let (position, ahead) = music.place(&self.clock);
    let at = now + Duration::from_secs_f64(ahead);
    let crossfading = self.active_music.is_some();
    let followed_from = match crossfading {
      true => at + crossfade / 2,
      false => at,
    };
    let tracks = &mut self.music_clock.tracks;
    tracks.retain(|clocked| clocked.heard_until.is_none_or(|until| until > now));
    // what's playing fades out over the crossfade, and is followed until halfway through it
    for clocked in tracks.iter_mut() {
      if clocked.heard_until.is_none() {
        clocked.heard_until = Some(followed_from.max(now + crossfade));
        clocked.fade_out = crossfade;
      }
    }
    let (loop_start, loop_end) = music.loop_region();
    tracks.push(ClockedTrack {
      track: track.name.clone(),
      position,
      at,
      loop_start,
      loop_end,
      bpm: track.details.bpm,
      first_beat: track.details.first_beat.unwrap_or(0.0),
      followed_from,
      heard_until: None,
      fade_in,
      fade_out: Duration::ZERO,
      analysis: analysis.map(LoadedAnalysis),
    });
  }

  /// Schedule the music's next pass once the last has started
  pub fn update_music(&mut self) {
    if let Some(music) = &mut self.active_music {
      music.update(&mut self.music_track, &self.clock);
    }
  }

  /// How far into the music it is, in seconds. A dead stream leaves the clock where it stopped, so after a lost device
  /// this says where the music was cut off.
  pub fn music_position(&self) -> Option<f64> {
    Some(self.active_music.as_ref()?.position(&self.clock))
  }

  /// Turns the music down while a voice is heard, a line from the queue or a scene's callout sound, and back up once
  /// none is
  pub fn duck_under_voices(&mut self) {
    let voiced = self.active_callout.is_some()
      || self
        .playback_sfx
        .values()
        .flatten()
        .any(|sound| sound.callout && sound.handle.state() != PlaybackState::Stopped);
    if voiced == self.ducked {
      return;
    }
    self.ducked = voiced;
    let volume = match voiced {
      true => Decibels(CALLOUT_DUCK_DB),
      false => Decibels(0.0),
    };
    self.music_track.set_volume(
      volume,
      Tween {
        duration: Duration::from_millis(200),
        ..Default::default()
      },
    );
  }
}

pub(super) struct ActiveCallout {
  pub key: &'static str,
  /// The number its request was given
  pub line: u64,
  pub lead_in: Option<&'static str>,
  pub ends: LineEnd,
}

/// What says a line is over
pub(super) enum LineEnd {
  /// Its last sound has stopped
  Sound(StaticSoundHandle),
  /// The scene saying it has completed or been stopped, as [`SoundSystem`](crate::SoundSystem) says
  Scene,
}

fn volume_decibels(db: Option<f32>) -> Decibels {
  db.map_or(Decibels::SILENCE, Decibels)
}
/// A volume where 1.0 is as recorded, in decibels. Nothing is silence.
fn amplitude_to_db(amplitude: f32) -> Decibels {
  match amplitude > 0.0 {
    true => Decibels(20.0 * amplitude.log10()),
    false => Decibels::SILENCE,
  }
}

/// A sound a scene's sound layer plays
struct SceneSfx {
  /// The layer that plays it, by its place among the scene's layers
  layer: usize,
  handle: StaticSoundHandle,
  /// When it starts, or started
  starts: Instant,
  /// A voice, which the music is turned down under
  callout: bool,
}

/// A volume moving through points in time
struct VolumeMove {
  /// When each volume is reached, in order, the ones passed taken off
  points: VecDeque<(Instant, f32)>,
  /// The point the sounds were last sent toward, so they're sent once for each
  heading_to: Option<Instant>,
}

impl VolumeMove {
  /// Through `points`, each a volume where 1.0 is as recorded at a time from `now`
  fn new(points: &[(Duration, f32)], now: Instant) -> Self {
    Self {
      points: points
        .iter()
        .map(|(after, volume)| (now + *after, *volume))
        .collect(),
      heading_to: None,
    }
  }

  /// Moves on to `now`. Gives the volume its sounds head for next and how, when that's changed since the last time,
  /// and when it next needs moving on, or `None` once it's at its last point.
  fn move_on(&mut self, now: Instant) -> (Option<(Decibels, Tween)>, Option<Instant>) {
    let mut passed = None;
    while self.points.front().is_some_and(|(at, _)| *at <= now) {
      passed = self.points.pop_front();
    }
    let tween = |volume: f32, over: Duration| {
      let tween = Tween {
        duration: over,
        ..Default::default()
      };
      (amplitude_to_db(volume), tween)
    };
    match self.points.front() {
      Some(&(at, _)) if self.heading_to == Some(at) => (None, Some(at)),
      Some(&(at, volume)) => {
        self.heading_to = Some(at);
        (Some(tween(volume, at - now)), Some(at))
      }
      // a change straight away is still eased a little, as a jump clicks
      None => (passed.map(|(_, volume)| tween(volume, VOLUME_JUMP)), None),
    }
  }
}
