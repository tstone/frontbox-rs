use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use cpal::StreamError;
use frontbox_core::prelude::*;
use frontbox_scene::PlaybackId;
use kira::clock::{ClockHandle, ClockSpeed};
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, Decibels, ResourceLimitReached, StartTime, Tween};

use super::music::Music;
use super::sound_manager_message::Volumes;
use crate::SoundKey;
use crate::callout::CalloutRequest;

/// How far the music drops while a callout plays
const CALLOUT_DUCK_DB: f32 = -12.0;
/// How long a sound cut off before its end takes to fade out, or one started partway in to fade in, as starting or
/// stopping one at once clicks
const CUT_FADE: Duration = Duration::from_millis(15);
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
  /// At the level the game mixes callouts at, plus the operator's callout volume
  callout_track: TrackHandle,
  /// The level the game mixes callouts at, in decibels
  callout_mix: f32,
  /// The operator's callout volume, in decibels. `None` is silent.
  callout_volume: Option<f32>,
  /// Times music passes, so each loop starts on the audio thread's clock rather than on a tick
  clock: ClockHandle,
  active_music: Option<Music>,
  /// The sounds each scene playback is still playing, to cut them off if it's stopped
  playback_sfx: HashMap<PlaybackId, Vec<StaticSoundHandle>>,
  /// The line being said. The [`SoundManager`](super::SoundManager) moves through its queue with this.
  pub active_callout: Option<ActiveCallout>,
  /// When kira last heard from the audio driver
  last_heartbeat: Instant,
}

impl Output {
  /// An output playing at the operator's `volumes`, with callouts mixed at `callout_mix` decibels
  pub fn new(
    mut manager: AudioManager,
    volumes: Volumes,
    callout_mix: f32,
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
    let callout_track = manager.add_sub_track(
      TrackBuilder::default().volume(callout_decibels(callout_mix, volumes.callouts)),
    )?;
    let mut clock = manager.add_clock(ClockSpeed::TicksPerSecond(1.0))?;
    clock.start();
    Ok(Self {
      manager,
      sfx_track,
      music_volume_track,
      music_track,
      callout_track,
      callout_mix,
      callout_volume: volumes.callouts,
      clock,
      active_music: None,
      playback_sfx: HashMap::new(),
      active_callout: None,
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

  /// Play a sound at `volume`, where 1.0 is as recorded, from `skip` into it, and fade it out by `length` if given.
  /// One played for a `playback` is kept track of until it ends, for [`stop_playback_sfx`](Self::stop_playback_sfx).
  pub fn play_sfx(
    &mut self,
    key: &str,
    sound: StaticSoundData,
    volume: f32,
    skip: Duration,
    length: Option<Duration>,
    playback: Option<PlaybackId>,
  ) {
    log::debug!(target: "frontbox::sound", "🔊 Playing SFX '{}'", key);
    let mut sound = sound.volume(amplitude_to_db(volume));
    if !skip.is_zero() {
      // starting partway in clicks as stopping early does
      sound = sound
        .start_position(skip.as_secs_f64())
        .fade_in_tween(Tween {
          duration: CUT_FADE,
          ..Default::default()
        });
    }
    match self.sfx_track.play(sound) {
      Ok(mut handle) => {
        if let Some(length) = length {
          let fade = CUT_FADE.min(length);
          handle.stop(Tween {
            start_time: StartTime::Delayed(length - fade),
            duration: fade,
            ..Default::default()
          });
        }
        if let Some(playback) = playback {
          self.playback_sfx.entry(playback).or_default().push(handle);
        }
      }
      Err(e) => log::error!(target: "frontbox::sound", "Failed to play SFX '{}': {:?}", key, e),
    }
  }

  /// Fade out the sounds a scene playback is still playing
  pub fn stop_playback_sfx(&mut self, playback: PlaybackId) {
    let Some(handles) = self.playback_sfx.remove(&playback) else {
      return;
    };
    log::debug!(target: "frontbox::sound", "🔊 Cutting off the sounds of {:?}", playback);
    for mut handle in handles {
      handle.stop(Tween {
        duration: CUT_FADE,
        ..Default::default()
      });
    }
  }

  /// Let go of the scene sounds that have ended
  pub fn forget_ended_sfx(&mut self) {
    self.playback_sfx.retain(|_, handles| {
      handles.retain(|handle| handle.state() != PlaybackState::Stopped);
      !handles.is_empty()
    });
  }

  /// Start a line, with its lead-in unless it follows on from a line that already had it. Returns the handle of the
  /// line's last sound, which says when the line is over.
  pub fn start_callout(
    &mut self,
    sounds: &HashMap<SoundKey, StaticSoundData>,
    request: &CalloutRequest,
    follows_on: bool,
  ) -> Option<StaticSoundHandle> {
    let Some(sound) = sounds.get(request.key()).cloned() else {
      log::error!(target: "frontbox::sound", "🗣️ Callout with key '{}' not found", request.key());
      return None;
    };
    let mut line = vec![sound];
    for key in request.then_keys() {
      match sounds.get(*key) {
        Some(sound) => line.push(sound.clone()),
        None => {
          log::error!(target: "frontbox::sound", "🗣️ Callout with key '{}' not found, in line '{}'", key, request.key())
        }
      }
    }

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
    last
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
    self.callout_volume = volumes.callouts;
    self.update_callout_track();
  }

  /// Mix callouts at `db` decibels, where 0 is as recorded
  pub fn set_callout_mix(&mut self, db: f32) {
    self.callout_mix = db;
    self.update_callout_track();
  }

  fn update_callout_track(&mut self) {
    self.callout_track.set_volume(
      callout_decibels(self.callout_mix, self.callout_volume),
      Tween::default(),
    );
  }

  /// Crossfade into the music at `path` from `from` seconds in, looping it until it's stopped. The crossfade is also
  /// used between each loop. Returns whether it plays.
  pub fn start_music(&mut self, path: &Path, crossfade: Duration, from: f64) -> bool {
    let sound = match StaticSoundData::from_file(path) {
      Ok(sound) => sound,
      Err(e) => {
        log::error!(target: "frontbox::sound", "🎵 Failed to load music {}: {:?}", path.display(), e);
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
      path,
      sound,
      crossfade,
      from,
      fade_in,
    ) {
      Ok(music) => {
        log::info!(target: "frontbox::sound", "🎵 Playing music {}", path.display());
        if let Some(mut old_music) = self.active_music.replace(music) {
          old_music.crossfade_out(crossfade);
        }
        true
      }
      Err(e) => {
        log::error!(target: "frontbox::sound", "🎵 Failed to play music {}: {:?}", path.display(), e);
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
    true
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

  pub fn duck_music(&mut self) {
    self.music_track.set_volume(
      Decibels(CALLOUT_DUCK_DB),
      Tween {
        duration: Duration::from_millis(200),
        ..Default::default()
      },
    );
  }

  pub fn unduck_music(&mut self) {
    self.music_track.set_volume(
      Decibels(0.0),
      Tween {
        duration: Duration::from_millis(200),
        ..Default::default()
      },
    );
  }
}

pub(super) struct ActiveCallout {
  pub key: &'static str,
  pub lead_in: Option<&'static str>,
  pub handle: StaticSoundHandle,
}

fn volume_decibels(db: Option<f32>) -> Decibels {
  db.map_or(Decibels::SILENCE, Decibels)
}

/// Callouts mixed at `mix` decibels, turned down by the operator's `volume`
fn callout_decibels(mix: f32, volume: Option<f32>) -> Decibels {
  volume_decibels(volume.map(|volume| mix + volume))
}

/// A volume where 1.0 is as recorded, in decibels. Nothing is silence.
fn amplitude_to_db(amplitude: f32) -> Decibels {
  match amplitude > 0.0 {
    true => Decibels(20.0 * amplitude.log10()),
    false => Decibels::SILENCE,
  }
}
