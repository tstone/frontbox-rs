use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::time::Instant;

use frontbox_core::connection_retry_wait;
use frontbox_core::prelude::*;
use frontbox_scene::MusicClock;
use kira::sound::PlaybackState;
use kira::sound::static_sound::StaticSoundData;
use tokio::sync::oneshot::error::TryRecvError;
use tokio::sync::{mpsc, oneshot};
use tokio::time::MissedTickBehavior;

use super::connection::Connection;
use super::output::{ActiveCallout, LineEnd, Output};
use super::output_device::{Opened, OutputDevice};
use super::sound_manager_message::{LineReport, MusicTrack, SoundManagerMessage, Sfx, Volumes};
use crate::SoundKey;
use crate::callout::{CalloutQueue, CalloutRequest};

/// How often the manager checks on callouts and the output
const TICK: Duration = Duration::from_millis(100);

/// Plays the sounds [`SoundSystem`](crate::SoundSystem) asks for. It owns the connection to the audio device, opening
/// it in the background, retrying with a growing wait until it can, and opening it again whenever it's lost. What the
/// game has asked for (preloaded sounds, the volumes, the music) is kept here rather than on the connection, so it
/// carries over to a new one.
pub(crate) struct SoundManager {
  device: OutputDevice,
  rx: mpsc::UnboundedReceiver<SoundManagerMessage>,
  completed_tx: mpsc::UnboundedSender<LineReport>,
  /// Where the music being heard is, sent to the game each time it changes
  clock_tx: mpsc::UnboundedSender<MusicClock>,
  clock_sent: MusicClock,
  sounds: HashMap<SoundKey, StaticSoundData>,
  /// The operator's
  volumes: Volumes,
  /// The music asked for, so it can be picked up again on a new connection
  music: Option<MusicRequest>,
  /// The music is paused: it's kept, with where it was, but doesn't play until resumed
  music_paused: bool,
  // callouts can only play one at a time. If multiple are triggered in quick succession, they will be queued up and played one after another
  callout_queue: CalloutQueue,
  connection: Connection,
}

impl SoundManager {
  pub fn new(
    device: OutputDevice,
    rx: mpsc::UnboundedReceiver<SoundManagerMessage>,
    completed_tx: mpsc::UnboundedSender<LineReport>,
    clock_tx: mpsc::UnboundedSender<MusicClock>,
  ) -> Self {
    Self {
      device,
      rx,
      completed_tx,
      clock_tx,
      clock_sent: MusicClock::default(),
      sounds: HashMap::new(),
      volumes: Volumes::default(),
      music: None,
      music_paused: false,
      callout_queue: CalloutQueue::default(),
      connection: Connection::Waiting {
        retry_at: Instant::now(),
        failures: 0,
      },
    }
  }

  /// Runs until the [`SoundSystem`](crate::SoundSystem) is dropped
  pub async fn run(mut self) {
    self.connect(0);

    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
      // a scene sound layer's volume moves on between ticks, at each of its points
      let volume_moves = match &mut self.connection {
        Connection::Connected(output) => output.move_volumes(Instant::now()),
        _ => None,
      };
      tokio::select! {
        message = self.rx.recv() => match message {
          Some(message) => self.handle(message),
          None => break,
        },
        _ = tick.tick() => self.on_tick(),
        _ = sleep_until(volume_moves) => {}
      }
      self.send_clock();
    }
  }

  /// Sends the game where the music being heard is, if that's changed. With no output, there's none.
  fn send_clock(&mut self) {
    let clock = match &self.connection {
      Connection::Connected(output) => output.music_clock().clone(),
      _ => MusicClock::default(),
    };
    if clock != self.clock_sent {
      self.clock_sent = clock.clone();
      let _ = self.clock_tx.send(clock);
    }
  }

  fn handle(&mut self, message: SoundManagerMessage) {
    match message {
      SoundManagerMessage::PreloadPath(name, path) => self.preload(name, path),
      SoundManagerMessage::PreloadEmbedded(name, bytes) => self.preload_embedded(name, bytes),
      SoundManagerMessage::PreloadAdded(name, bytes) => self.preload_embedded(name, bytes),
      SoundManagerMessage::PlaySfx(sfx) => self.play_sfx(sfx),
      SoundManagerMessage::SetSceneSoundVolume(scene, points) => {
        if let Connection::Connected(output) = &mut self.connection {
          output.set_scene_sound_volume(scene, &points, Instant::now());
        }
      }
      SoundManagerMessage::CancelPendingSfx(playback) => {
        if let Connection::Connected(output) = &mut self.connection {
          output.cancel_pending_sfx(playback, Instant::now());
        }
      }
      SoundManagerMessage::StopPlaybackSfx(playback) => {
        if let Connection::Connected(output) = &mut self.connection {
          output.stop_playback_sfx(playback);
        }
      }
      SoundManagerMessage::PlayCallout(request) => self.play_callout(request),
      SoundManagerMessage::SceneLineEnded(line) => self.scene_line_ended(line),
      SoundManagerMessage::SetVolumes(volumes) => self.set_volumes(volumes),
      SoundManagerMessage::PlayMusic(path, crossfade, from) => self.play_music(path, crossfade, from),
      SoundManagerMessage::StopMusic(crossfade) => self.stop_music(crossfade),
      SoundManagerMessage::PauseMusic(fade) => self.pause_music(fade),
      SoundManagerMessage::ResumeMusic => self.resume_music(),
    }
  }

  fn on_tick(&mut self) {
    let now = Instant::now();
    self.update_connection(now);
    if let Connection::Connected(output) = &mut self.connection {
      output.update_music();
      output.correct_music_clock(now);
      output.forget_ended_sfx();
    }

    for stale in self.callout_queue.take_stale(now) {
      report(&self.completed_tx, &stale, false);
    }

    // a line whose last sound has stopped is over, and the next one waiting is said
    if let Connection::Connected(output) = &self.connection
      && let Some(active) = &output.active_callout
      && let LineEnd::Sound(handle) = &active.ends
      && handle.state() == PlaybackState::Stopped
    {
      let _ = self.completed_tx.send(LineReport::Completed {
        line: active.line,
        key: active.key,
        played: true,
      });
      self.start_next_callout();
    }
    if let Connection::Connected(output) = &mut self.connection {
      output.duck_under_voices();
    }
  }

  /// The scene saying `line` is over, so the line is, and the next one waiting is said
  fn scene_line_ended(&mut self, line: u64) {
    let Connection::Connected(output) = &self.connection else {
      return;
    };
    let Some(active) = &output.active_callout else {
      return;
    };
    if active.line != line || !matches!(active.ends, LineEnd::Scene) {
      return;
    }
    let _ = self.completed_tx.send(LineReport::Completed {
      line,
      key: active.key,
      played: true,
    });
    self.start_next_callout();
  }

  // --- Connection ---

  /// Start an attempt to open the output. It runs off the async runtime, as finding and opening a device blocks, and
  /// the next ticks pick up its result.
  fn connect(&mut self, failures: u32) {
    let (tx, rx) = oneshot::channel();
    let device = self.device;
    tokio::task::spawn_blocking(move || {
      let _ = tx.send(device.open());
    });
    self.connection = Connection::Connecting {
      result: rx,
      failures,
    };
  }

  fn update_connection(&mut self, now: Instant) {
    match &mut self.connection {
      Connection::Connected(output) => {
        if let Err(reason) = output.check_health(now) {
          log::warn!(target: "frontbox::sound", "🔇 Lost the audio output ({}), reconnecting", reason);
          self.close_output();
          self.connect(0);
        }
      }
      Connection::Connecting { result, failures } => {
        let failures = *failures;
        match result.try_recv() {
          Ok(Ok(opened)) => self.on_opened(opened, failures, now),
          Ok(Err(reason)) => self.retry_later(failures + 1, reason, now),
          Err(TryRecvError::Empty) => {}
          Err(TryRecvError::Closed) => self.retry_later(
            failures + 1,
            "the attempt ended without an answer".into(),
            now,
          ),
        }
      }
      Connection::Waiting { retry_at, failures } => {
        if now >= *retry_at {
          let failures = *failures;
          self.connect(failures);
        }
      }
    }
  }

  fn on_opened(&mut self, opened: Opened, failures: u32, now: Instant) {
    let output = match Output::new(opened.manager, self.volumes, now) {
      Ok(output) => output,
      Err(_) => {
        self.retry_later(
          failures + 1,
          "kira couldn't add the music and callout tracks".into(),
          now,
        );
        return;
      }
    };
    if failures == 0 {
      log::info!(target: "frontbox::sound", "🔊 Audio output open on '{}'", opened.name);
    } else {
      log::info!(
        target: "frontbox::sound",
        "🔊 Audio output open on '{}', after {} failed attempts",
        opened.name,
        failures
      );
    }
    self.connection = Connection::Connected(output);

    if !self.music_paused
      && let Some(music) = self.music.take()
    {
      self.start_music(music);
    }
    self.start_next_callout();
  }

  fn retry_later(&mut self, failures: u32, reason: String, now: Instant) {
    let wait = connection_retry_wait(failures);
    // the first failure is worth knowing about, then once in a while so a device that never turns up isn't silent
    if failures == 1 || failures.is_multiple_of(12) {
      log::warn!(
        target: "frontbox::sound",
        "🔇 Couldn't open the audio output ({}), attempt {}. Retrying in {:?}",
        reason,
        failures,
        wait
      );
    } else {
      log::debug!(
        target: "frontbox::sound",
        "🔇 Couldn't open the audio output ({}), attempt {}. Retrying in {:?}",
        reason,
        failures,
        wait
      );
    }
    self.connection = Connection::Waiting {
      retry_at: now + wait,
      failures,
    };
    // lines can't wait for an output that may be a while, as something may be waiting on them being done with
    self.flush_callouts();
  }

  /// Let go of the output, reporting the line it was saying as not played
  fn close_output(&mut self) {
    let closed = std::mem::replace(
      &mut self.connection,
      Connection::Waiting {
        retry_at: Instant::now(),
        failures: 0,
      },
    );
    if let Connection::Connected(output) = closed {
      if let Some(active) = &output.active_callout {
        let _ = self.completed_tx.send(LineReport::Completed {
          line: active.line,
          key: active.key,
          played: false,
        });
      }
      // the next output picks the music up where this one cut it off
      if let (Some(music), Some(position)) = (&mut self.music, output.music_position()) {
        music.from = position;
      }
    }
    self.flush_callouts();
  }

  // --- Messages ---

  fn preload(&mut self, name: SoundKey, path: impl AsRef<Path>) {
    log::debug!(target: "frontbox::sound", "Preloading sound '{}' at {:?}", name, path.as_ref());
    match StaticSoundData::from_file(path.as_ref()) {
      Ok(sound) => {
        self.sounds.insert(name, sound);
      }
      Err(e) => log::error!(
        target: "frontbox::sound",
        "Failed to preload sound {}: {:?}",
        path.as_ref().display(),
        e
      ),
    }
  }

  fn preload_embedded(&mut self, name: SoundKey, bytes: impl AsRef<[u8]> + Send + Sync + 'static) {
    log::debug!(
      target: "frontbox::sound",
      "Preloading embedded sound '{}' ({} bytes)",
      name,
      bytes.as_ref().len()
    );
    match StaticSoundData::from_cursor(Cursor::new(bytes)) {
      Ok(sound) => {
        self.sounds.insert(name, sound);
      }
      Err(e) => {
        log::error!(target: "frontbox::sound", "Failed to preload embedded sound {}: {:?}", name, e)
      }
    }
  }

  fn play_sfx(&mut self, sfx: Sfx) {
    let Some(sound) = self.sounds.get(&sfx.key) else {
      log::error!(target: "frontbox::sound", "🔊 Sound with key '{}' not found", sfx.key);
      return;
    };
    let Connection::Connected(output) = &mut self.connection else {
      log::debug!(target: "frontbox::sound", "🔇 No audio output, skipped SFX '{}'", sfx.key);
      return;
    };
    output.play_sfx(&sfx, sound.clone(), Instant::now());
  }

  fn play_callout(&mut self, request: CalloutRequest) {
    // lines wait while an attempt is under way, as the output is likely moments off, but not once one has failed
    if let Connection::Waiting { .. } = self.connection {
      log::debug!(target: "frontbox::sound", "🔇 No audio output, skipped callout '{}'", request.key());
      report(&self.completed_tx, &request, false);
      return;
    }
    for replaced in self.callout_queue.push(request, Instant::now()) {
      report(&self.completed_tx, &replaced, false);
    }
    if let Connection::Connected(output) = &self.connection
      && output.active_callout.is_none()
    {
      self.start_next_callout();
    }
  }

  /// Say the next line that can be said, or give the music its volume back if there's none
  fn start_next_callout(&mut self) {
    let Connection::Connected(output) = &mut self.connection else {
      return;
    };
    let previous_lead_in = output
      .active_callout
      .as_ref()
      .and_then(|active| active.lead_in);
    while let Some(mut request) = self.callout_queue.pop() {
      let follows_on = previous_lead_in.is_some() && previous_lead_in == request.lead_in_key();
      if let Some((ends, delay)) = output.start_callout(&self.sounds, &request, follows_on) {
        if let Some(scene) = request.scene.take() {
          let _ = self.completed_tx.send(LineReport::SceneStarting {
            line: request.line,
            delay,
            scene,
          });
        }
        output.active_callout = Some(ActiveCallout {
          key: request.key(),
          line: request.line,
          lead_in: request.lead_in_key(),
          ends,
        });
        output.duck_under_voices();
        return;
      }
      report(&self.completed_tx, &request, false);
    }
    output.active_callout = None;
    output.duck_under_voices();
  }

  /// Report every waiting line as not played
  fn flush_callouts(&mut self) {
    while let Some(request) = self.callout_queue.pop() {
      report(&self.completed_tx, &request, false);
    }
  }

  fn set_volumes(&mut self, volumes: Volumes) {
    self.volumes = volumes;
    if let Connection::Connected(output) = &mut self.connection {
      output.set_volumes(volumes);
    }
  }

  fn play_music(&mut self, track: MusicTrack, crossfade: Duration, from: f64) {
    let music = MusicRequest {
      track,
      crossfade,
      from,
    };
    if self.music_paused {
      // plays from there once resumed
      self.music = Some(music);
    } else if let Connection::Connected(_) = self.connection {
      self.start_music(music);
    } else {
      log::info!(
        target: "frontbox::sound",
        "🎵 No audio output yet, music '{}' will start once there is one",
        music.track.name
      );
      self.music = Some(music);
    }
  }

  /// Start music on the open output, remembering it if it plays
  fn start_music(&mut self, music: MusicRequest) {
    let Connection::Connected(output) = &mut self.connection else {
      return;
    };
    self.music = output
      .start_music(&music.track, music.crossfade, music.from)
      .then_some(music);
  }

  fn stop_music(&mut self, crossfade: Duration) {
    let had_music = self.music.take().is_some();
    let stopped = match &mut self.connection {
      Connection::Connected(output) => output.stop_music(crossfade),
      _ => false,
    };
    if stopped {
      log::info!(target: "frontbox::sound", "🎵 Stopping music");
    } else if !had_music {
      log::info!(target: "frontbox::sound", "Stop music requested, but no music track was active");
    }
  }

  fn pause_music(&mut self, fade: Duration) {
    if self.music_paused {
      return;
    }
    self.music_paused = true;
    let Connection::Connected(output) = &mut self.connection else {
      return;
    };
    if let (Some(music), Some(position)) = (&mut self.music, output.music_position()) {
      music.from = position;
      output.stop_music(fade);
      log::info!(target: "frontbox::sound", "🎵 Pausing music");
    }
  }

  fn resume_music(&mut self) {
    if !self.music_paused {
      return;
    }
    self.music_paused = false;
    // without an output, it's kept to start once there is one
    if let Connection::Connected(_) = self.connection
      && let Some(music) = self.music.take()
    {
      log::info!(target: "frontbox::sound", "🎵 Resuming music");
      self.start_music(music);
    }
  }
}

/// Music asked for, and where to pick it up on the next output
struct MusicRequest {
  track: MusicTrack,
  /// Into the music, and between each loop
  crossfade: Duration,
  /// Seconds into the track
  from: f64,
}

fn report(completed_tx: &mpsc::UnboundedSender<LineReport>, request: &CalloutRequest, played: bool) {
  let _ = completed_tx.send(LineReport::Completed {
    line: request.line,
    key: request.key(),
    played,
  });
}

/// Waits until `at`, or forever without one
async fn sleep_until(at: Option<Instant>) {
  match at {
    Some(at) => tokio::time::sleep_until(at.into()).await,
    None => std::future::pending().await,
  }
}
