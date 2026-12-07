use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use frontbox_core::prelude::app_tracer::SoundPreviewRequested;
use frontbox_core::prelude::*;
use frontbox_scene::{
  Completes, Moment, MusicClock, PlayableScene, PlaybackId, Scene, ScenePlaybackStopped, SceneSystem, Sounds,
};
use tokio::sync::mpsc;

use crate::callout::CalloutRequest;
use crate::sound_manager::SoundManagerMessage::*;
use crate::sound_manager::{
  LineReport, MusicTrack, OutputDevice, SceneSound, Sfx, SoundManager, SoundManagerMessage, Volumes,
};
use crate::{CalloutCompleted, Music, SoundKey, Track, configs};

pub struct SoundSystem {
  device_name: &'static str,
  tx: mpsc::UnboundedSender<SoundManagerMessage>,
  completed_rx: mpsc::UnboundedReceiver<LineReport>,
  clock_rx: mpsc::UnboundedReceiver<MusicClock>,
  /// The manager's ends of the channels, until the system spawns and knows which device to play on
  manager_channels: Option<ManagerChannels>,
  /// Where the music being heard is, as the manager last said, before the speakers' delay
  music_clock: MusicClock,
  /// Lines asked for that haven't been reported done with
  callouts_pending: usize,
  /// The number the next line asked for is given, which the manager reports it by
  next_line: u64,
  /// Lines said by a scene that the manager has started, until their scene is over
  scene_lines: Vec<SceneLine>,
  /// The app's, where sounds are found by name. Until the system spawns, it's an empty one.
  resources: Arc<Resources>,
  /// Sounds from the app's resources that have been asked to load, by name
  content_loaded: HashSet<String>,
  /// Sounds from the app's resources asked for before the system spawned and had them
  load_on_spawn: Vec<String>,
  /// Music asked for before the system spawned and had the app's resources, its crossfade, and where it starts
  music_on_spawn: Option<(String, Duration, f64)>,
  /// How far each playback's sounds have been sent, so each start is played once
  playback_times: HashMap<PlaybackId, SentThrough>,
  /// The volume last sent for each sound layer that has played, so a change is sent once
  scene_volumes: HashMap<SceneSound, f32>,
}

impl SoundSystem {
  /// Play through the audio device whose name contains `device_name` on a hardware platform, or the computer's default
  /// output on a virtual one. The device is opened once the system spawns. Until it opens, and whenever it's lost after,
  /// it's tried again with a growing wait. Sounds can be preloaded and music asked for in the meantime, and carry over.
  ///
  /// It also plays the sound layers of the scenes the `SceneSystem` shows, loading their sounds from the app's
  /// resources: a file in the content folder, or else a sound code added, such as those frontbox comes with. Sounds
  /// that code added are loaded when the system spawns, and files the first time they play. A playback that completes
  /// lets its sounds play out, and one stopped before then has them cut off.
  pub fn new(device_name: &'static str) -> Self {
    let (tx, rx) = mpsc::unbounded_channel();
    let (completed_tx, completed_rx) = mpsc::unbounded_channel();
    let (clock_tx, clock_rx) = mpsc::unbounded_channel();
    Self {
      device_name,
      tx,
      completed_rx,
      clock_rx,
      manager_channels: Some(ManagerChannels {
        rx,
        completed_tx,
        clock_tx,
      }),
      music_clock: MusicClock::default(),
      callouts_pending: 0,
      next_line: 0,
      scene_lines: Vec::new(),
      resources: Arc::default(),
      content_loaded: HashSet::new(),
      load_on_spawn: Vec::new(),
      music_on_spawn: None,
      playback_times: HashMap::new(),
      scene_volumes: HashMap::new(),
    }
  }

  /// A system as if spawned on `resources`, with the manager's end of its channel to see what it's asked for
  #[cfg(test)]
  pub(crate) fn spawned_for_test(
    resources: Arc<Resources>,
  ) -> (Self, mpsc::UnboundedReceiver<SoundManagerMessage>) {
    let mut sound = Self::new("test");
    let rx = sound.manager_channels.take().unwrap().rx;
    sound.resources = resources;
    (sound, rx)
  }

  pub fn preload(&mut self, name: impl Into<SoundKey>, path: impl AsRef<Path>) {
    let _ = self
      .tx
      .send(PreloadPath(name.into(), path.as_ref().to_path_buf()));
  }

  pub fn preload_embedded(&mut self, name: impl Into<SoundKey>, bytes: &'static [u8]) {
    let _ = self.tx.send(PreloadEmbedded(name.into(), bytes));
  }

  /// Load the sounds a scene plays from the app's resources, so the first of them isn't late while it loads. A
  /// scene's sounds that are files are otherwise loaded the first time it plays.
  pub fn preload_scene(&mut self, scene: &Scene) {
    for name in scene.sound_names() {
      match self.manager_channels.is_some() {
        true => self.load_on_spawn.push(name.to_string()),
        false => _ = self.load_from_content(name),
      }
    }
  }

  /// Play the sound named `name` in the app's resources once all the way through: a file in the content folder
  /// (`sounds/zap.mp3`), or else one code added (`frontbox/sounds/menu-up.mp3`). A file is loaded the first time.
  pub fn play_sound(&mut self, name: &str) {
    self.play_from_content(Sfx::new(name.to_string()));
  }

  /// Play a pre-loaded wave file once all the way through
  pub fn play_sfx(&mut self, key: impl Into<SoundKey>) {
    let _ = self.tx.send(PlaySfx(Sfx::new(key)));
  }

  /// Play the wave AND duck any music that is currently playing, then restore the music volume after the sound finishes.
  /// Lines play one at a time, and [`CalloutCompleted`] says when this one is done with. A line said by a scene
  /// ([`CalloutRequest::scene`]) is played on the `SceneSystem` when its turn comes.
  pub fn play_callout(&mut self, request: impl Into<CalloutRequest>) {
    let mut request = request.into();
    request.line = self.next_line;
    self.next_line += 1;
    self.callouts_pending += 1;
    let _ = self.tx.send(PlayCallout(request));
  }

  /// Whether a line is being said or waiting to be, to keep other sounds from talking over it. Known as of the last
  /// tick, so a line that just ended can still count for up to one.
  pub fn callout_pending(&self) -> bool {
    self.callouts_pending > 0
  }

  /// Play the music track named `name` ([`Music`]), such as `music/district.mp3`, over and over until it's stopped or
  /// other music replaces it, looping and turned up or down as its [`Track`] file says. `crossfade` is how long it
  /// takes to fade in from music already playing, and how long each loop crossfades into the next, unless its track file
  /// gives its own. With no crossfade, it loops with no gap.
  ///
  /// A game asks [`MusicSystem`](crate::MusicSystem) for music rather than calling this, as it calls this itself and
  /// expects to be the only one that does.
  pub fn play_music(&mut self, name: &str, crossfade: Duration) {
    self.play_music_from(name, crossfade, 0.0);
  }

  /// [`play_music`](Self::play_music) from `from` seconds into the track, as when someone wants to hear a part of it.
  /// Picked up partway in, it fades in briefly rather than clicking.
  pub fn play_music_from(&mut self, name: &str, crossfade: Duration, from: f64) {
    if self.manager_channels.is_some() {
      // the app's resources aren't known until it spawns
      self.music_on_spawn = Some((name.to_string(), crossfade, from));
      return;
    }
    match self.resources.find::<Music>(name) {
      Ok(found) => {
        let details = Track::of(name, &self.resources);
        let crossfade = details
          .crossfade
          .map_or(crossfade, Duration::from_secs_f64);
        let track = MusicTrack {
          name: name.to_string(),
          found,
          details,
          resources: self.resources.clone(),
        };
        let _ = self.tx.send(PlayMusic(track, crossfade, from.max(0.0)));
      }
      Err(err) => log::error!(target: "frontbox::sound", "🎵 Can't play music: {}", err),
    }
  }

  /// Fade out the music over `fade`
  pub fn stop_music(&mut self, fade: Duration) {
    self.music_on_spawn = None;
    let _ = self.tx.send(StopMusic(fade));
  }

  /// Fade out the music over `fade`, and keep where it was for [`resume_music`](Self::resume_music). Music asked for
  /// while paused waits for it too.
  pub fn pause_music(&mut self, fade: Duration) {
    let _ = self.tx.send(PauseMusic(fade));
  }

  /// Pick the music up where [`pause_music`](Self::pause_music) left it
  pub fn resume_music(&mut self) {
    let _ = self.tx.send(ResumeMusic);
  }

  /// Play a sound from the app's resources, its key its name there, loading it first if it hasn't been
  fn play_from_content(&mut self, sfx: Sfx) {
    if self.load_from_content(&sfx.key) {
      let _ = self.tx.send(PlaySfx(sfx));
    }
  }

  /// Ask for a sound from the app's resources to be loaded, unless it already has been: its file in the content
  /// folder, or else the one code added. Returns whether it can be played.
  fn load_from_content(&mut self, name: &str) -> bool {
    if self.content_loaded.contains(name) {
      return true;
    }
    let key = SoundKey::Owned(name.to_string());
    let load = match self.resources.find::<Sounds>(name) {
      Ok(Found::File(path)) => PreloadPath(key, path),
      Ok(Found::Added(bytes)) => PreloadAdded(key, bytes),
      Err(err) => {
        log::error!(target: "frontbox::sound", "🔊 Can't play sound: {}", err);
        return false;
      }
    };
    self.content_loaded.insert(name.to_string());
    let _ = self.tx.send(load);
    true
  }

  /// Sends what each playback shown plays over the next tick, taken to be as long as this one (`tick`): the sounds it
  /// starts, each with how long from now it starts so it's started on the audio clock at its time rather than on a
  /// tick, and the volume of the layers whose sounds are playing, at points through the tick. A playback whose clock
  /// stopped or was put somewhere else has the sounds it was about to start dropped.
  fn play_scenes(&mut self, tick: Duration, ctx: &SystemContext) {
    let Some(scenes) = ctx.systems.get::<SceneSystem>() else {
      self.playback_times.clear();
      self.scene_volumes.clear();
      return;
    };
    let mut cancelled = Vec::new();
    let mut started = Vec::new();
    let mut changed = Vec::new();
    for (id, playback) in scenes.shown() {
      // one that's paused plays nothing, and goes on from where it's resumed
      if playback.is_paused() {
        if self.playback_times.remove(&id).is_some() {
          cancelled.push(id);
        }
        continue;
      }
      let moment = playback.moment();
      let speed = playback.speed();
      let from = playback.played_from();
      let ahead = moment.time + tick.as_secs_f32() * speed;
      let sent = SentThrough {
        time: moment.time,
        from,
        through: ahead,
      };
      let after = match self.playback_times.insert(id, sent) {
        // a tick shorter than the last has nothing new to send
        Some(last) if last.from == from && last.time <= moment.time => {
          self.playback_times.get_mut(&id).unwrap().through = last.through.max(ahead);
          Some(last.through)
        }
        last => {
          // its clock was put somewhere else since the last tick
          if last.is_some() {
            cancelled.push(id);
          }
          // what it skipped isn't played, and at its top, it plays what's right there
          (from > 0.0).then_some(from)
        }
      };
      // seconds from now until the playback's clock is at `time`
      let from_now = |time: f32| match speed > 0.0 {
        true => Duration::from_secs_f32(((time - moment.time) / speed).max(0.0)),
        false => Duration::ZERO,
      };
      let scene = playback.scene();
      let until = Moment {
        time: ahead,
        ..moment
      };
      for start in scene.sounds_started(&until, after) {
        let layer = SceneSound {
          playback: id,
          layer: start.layer,
        };
        self.scene_volumes.insert(layer, start.volume);
        started.push((
          layer,
          start.sound.to_string(),
          start.volume,
          start.skip,
          start.length,
          from_now(start.time),
          start.callout,
        ));
      }

      // only the layers that have played have sounds to change
      let playing: Vec<usize> = scene
        .sound_volumes(&moment)
        .into_iter()
        .map(|(index, _)| index)
        .filter(|index| {
          self.scene_volumes.contains_key(&SceneSound {
            playback: id,
            layer: *index,
          })
        })
        .collect();
      if playing.is_empty() {
        continue;
      }
      let steps = (tick.as_secs_f32() / VOLUME_STEP.as_secs_f32()).ceil().max(1.0) as u32;
      let mut points: HashMap<usize, Vec<(Duration, f32)>> = HashMap::new();
      for step in 0..=steps {
        let after = (VOLUME_STEP * step).min(tick);
        let at = Moment {
          time: moment.time + after.as_secs_f32() * speed,
          ..moment
        };
        for (index, volume) in scene.sound_volumes(&at) {
          if playing.contains(&index) {
            points.entry(index).or_default().push((after, volume));
          }
        }
      }
      for (index, points) in points {
        let layer = SceneSound {
          playback: id,
          layer: index,
        };
        let last = self.scene_volumes.get_mut(&layer).unwrap();
        if points.iter().all(|(_, volume)| volume == last) {
          continue;
        }
        *last = points.last().map_or(*last, |(_, volume)| *volume);
        changed.push((layer, without_repeats(points)));
      }
    }
    // a paused playback keeps its time, so it doesn't play its top again when it's shown again
    self.playback_times.retain(|id, _| scenes.contains(*id));
    self
      .scene_volumes
      .retain(|layer, _| scenes.contains(layer.playback));
    drop(scenes);

    for playback in cancelled {
      let _ = self.tx.send(CancelPendingSfx(playback));
    }
    // started first, so a sound started this tick takes the change too
    for (layer, sound, volume, skip, length, delay, callout) in started {
      self.play_from_content(Sfx {
        volume,
        skip: seconds(skip),
        length: length.map(seconds),
        delay,
        scene: Some(layer),
        callout,
        ..Sfx::new(sound)
      });
    }
    for (layer, points) in changed {
      let _ = self.tx.send(SetSceneSoundVolume(layer, points));
    }
  }

  /// Plays the scenes of lines the manager has started, once their lead-in has played, and tells it when one is over:
  /// completed, stopped, or with no `SceneSystem` to play it
  fn play_scene_lines(&mut self, ctx: &SystemContext) {
    if self.scene_lines.is_empty() {
      return;
    }
    let now = Instant::now();
    let mut scenes = ctx.systems.get::<SceneSystem>();
    let tx = &self.tx;
    self.scene_lines.retain_mut(|line| {
      let Some(scenes) = scenes.as_deref_mut() else {
        log::warn!(target: "frontbox::sound", "🗣️ No SceneSystem to play the scene of a line");
        let _ = tx.send(SceneLineEnded(line.line));
        return false;
      };
      match line.playback {
        None if now >= line.starts => {
          line.playback = Some(scenes.play(&line.scene));
          true
        }
        None => true,
        Some(playback) if scenes.contains(playback) => true,
        Some(_) => {
          let _ = tx.send(SceneLineEnded(line.line));
          false
        }
      }
    });
  }

  /// Takes in what the manager reports about lines: emits [`CalloutCompleted`] for each one done with, and keeps the
  /// scene of each one starting to play
  fn take_line_reports(&mut self, ctx: &SystemContext) {
    while let Ok(report) = self.completed_rx.try_recv() {
      match report {
        LineReport::SceneStarting { line, delay, scene } => self.scene_lines.push(SceneLine {
          line,
          starts: Instant::now() + delay,
          scene,
          playback: None,
        }),
        LineReport::Completed { line, key, played } => {
          // a scene already playing plays on, as the output going lets go of a line it's saying
          self.scene_lines.retain(|scene_line| scene_line.line != line);
          self.callouts_pending = self.callouts_pending.saturating_sub(1);
          ctx.emit(CalloutCompleted { key, played });
        }
      }
    }
  }

  /// Sets the [`MusicClock`] to where the manager says the music is, as heard after the speakers' delay
  /// ([`configs::SOUND_DELAY`])
  fn publish_music_clock(&self, ctx: &SystemContext) {
    let clock = self
      .music_clock
      .delayed(ctx.config.get(&configs::SOUND_DELAY));
    if ctx.states.get::<MusicClock>() != clock {
      ctx.states.set(clock);
    }
  }

  /// Has the manager play at the operator's volumes ([`configs::volumes`])
  fn send_volumes(&self, ctx: &SystemContext) {
    let db = |config: &Config<u8>| configs::volume_db(ctx.config.get(config));
    let _ = self.tx.send(SetVolumes(Volumes {
      all: db(&configs::VOLUME),
      music: db(&configs::MUSIC_VOLUME),
      callouts: db(&configs::CALLOUT_VOLUME),
      sfx: db(&configs::SFX_VOLUME),
    }));
  }
}

impl System for SoundSystem {
  fn description() -> Option<&'static str> {
    Some("Plays music, sound effects, and callouts")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.resources = ctx.resources.clone();
    self.send_volumes(ctx);
    let Some(channels) = self.manager_channels.take() else {
      return;
    };
    // what code added is known now and small, so none of it is late the first time it plays
    let added: Vec<String> = self
      .resources
      .added::<Sounds>()
      .map(|(name, _)| name.to_owned())
      .collect();
    for name in added
      .into_iter()
      .chain(std::mem::take(&mut self.load_on_spawn))
    {
      self.load_from_content(&name);
    }
    if let Some((name, crossfade, from)) = self.music_on_spawn.take() {
      self.play_music_from(&name, crossfade, from);
    }
    let device = match ctx.platform {
      PlatformKind::Hardware => OutputDevice::Named(self.device_name),
      PlatformKind::Virtual => OutputDevice::SystemDefault,
    };
    // On a thread of its own, as decoding a sound blocks for a while, a long track for seconds. On the app's runtime
    // that would hold up other tasks on the same worker, such as the machine's, which keeps the watchdog fed.
    let manager = SoundManager::new(device, channels.rx, channels.completed_tx, channels.clock_tx);
    let started = std::thread::Builder::new()
      .name("sound".into())
      .spawn(move || {
        match tokio::runtime::Builder::new_current_thread()
          .enable_time()
          .build()
        {
          Ok(runtime) => runtime.block_on(manager.run()),
          Err(e) => {
            log::error!(target: "frontbox::sound", "🔇 Couldn't start the sound runtime: {}", e)
          }
        }
      });
    if let Err(e) = started {
      log::error!(target: "frontbox::sound", "🔇 Couldn't start the sound thread: {}", e);
    }
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    self.take_line_reports(ctx);
    let mut clock_changed = false;
    while let Ok(clock) = self.clock_rx.try_recv() {
      self.music_clock = clock;
      clock_changed = true;
    }
    if clock_changed {
      self.publish_music_clock(ctx);
    }
    // before the scenes' sounds are sent, so a line's scene that starts sends its first sounds this tick
    self.play_scene_lines(ctx);
    self.play_scenes(delta, ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(ConfigChanged(key)) = event.downcast_ref()
      && configs::volumes().iter().any(|volume| volume.key == *key)
    {
      self.send_volumes(ctx);
    } else if let Some(ConfigChanged(key)) = event.downcast_ref()
      && *key == configs::SOUND_DELAY.display().key
    {
      self.publish_music_clock(ctx);
    } else if let Some(preview) = event.downcast_ref::<SoundPreviewRequested>() {
      self.play_from_content(Sfx {
        volume: preview.volume,
        skip: seconds(preview.skip),
        length: preview.length.map(seconds),
        volumes: preview
          .volumes
          .iter()
          .map(|(after, volume)| (seconds(*after), *volume))
          .collect(),
        ..Sfx::new(preview.sound.clone())
      });
    } else if let Some(ScenePlaybackStopped { playback }) = event.downcast_ref() {
      let _ = self.tx.send(StopPlaybackSfx(*playback));
    }
  }
}

/// The [`SoundManager`]'s ends of the channels to and from it
struct ManagerChannels {
  rx: mpsc::UnboundedReceiver<SoundManagerMessage>,
  completed_tx: mpsc::UnboundedSender<LineReport>,
  clock_tx: mpsc::UnboundedSender<MusicClock>,
}

/// A line said by a scene, which the manager has started
struct SceneLine {
  /// The number its request was given
  line: u64,
  /// When the scene starts, once the lead-in has played
  starts: Instant,
  scene: PlayableScene<Completes>,
  /// Its scene's, once it's started
  playback: Option<PlaybackId>,
}

/// `seconds` as a duration, none for a negative one
fn seconds(seconds: f32) -> Duration {
  Duration::from_secs_f32(seconds.max(0.0))
}

/// How far apart in time the points a scene sound layer's volume is sent as are
const VOLUME_STEP: Duration = Duration::from_millis(10);

/// How far a playback's sounds have been sent
#[derive(Debug, Clone, Copy)]
struct SentThrough {
  /// Its scene time on the tick they were last sent
  time: f32,
  /// Where its clock last started moving from then, which a seek or a resume changes
  from: f32,
  /// The scene time sounds have been sent up to
  through: f32,
}

/// `points` without those between two of the same volume, which a line from one to the next passes anyway
fn without_repeats(points: Vec<(Duration, f32)>) -> Vec<(Duration, f32)> {
  let mut kept: Vec<(Duration, f32)> = Vec::with_capacity(points.len());
  for (index, point) in points.iter().enumerate() {
    let same_as_before = kept.last().is_some_and(|(_, volume)| *volume == point.1);
    let same_as_after = points.get(index + 1).is_some_and(|(_, volume)| *volume == point.1);
    if !(same_as_before && same_as_after) {
      kept.push(*point);
    }
  }
  kept
}

#[cfg(test)]
mod tests {
  use frontbox_gfx::animation::Cycle;
  use frontbox_gfx::scene::Timing;
  use frontbox_scene::{PlayableScene, ScenePlayer, SoundLayer};

  use super::*;

  /// A content folder of its own with the sounds the tests play
  fn content() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("frontbox-sound-{}-{id}", std::process::id()));
    std::fs::create_dir_all(folder.join("sounds")).unwrap();
    std::fs::create_dir_all(folder.join("music")).unwrap();
    for name in ["sounds/a.wav", "sounds/b.wav", "music/theme.mp3"] {
      std::fs::write(folder.join(name), b"").unwrap();
    }
    folder
  }

  /// A system as if spawned, with the manager's end of its channel to see what it asks for
  fn context() -> (TestContext, mpsc::UnboundedReceiver<SoundManagerMessage>) {
    let (context, rx, _) = reporting_context();
    (context, rx)
  }

  /// [`context`], with the manager's end of the channel it reports lines on
  fn reporting_context() -> (
    TestContext,
    mpsc::UnboundedReceiver<SoundManagerMessage>,
    mpsc::UnboundedSender<LineReport>,
  ) {
    let mut sound = SoundSystem::new("test");
    let channels = sound.manager_channels.take().unwrap();
    let (rx, completed_tx) = (channels.rx, channels.completed_tx);
    let mut resources = Resources::new(content());
    resources.add::<Sounds>("frontbox/sounds/added.mp3", Arc::from(&b"added"[..]));
    resources.add::<Sounds>("sounds/b.wav", Arc::from(&b"replaced"[..]));
    sound.resources = Arc::new(resources);
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.insert_system(sound);
    (context, rx, completed_tx)
  }

  fn scene(cycle: Cycle) -> PlayableScene {
    let layers = vec![
      SoundLayer::new("sounds/a.wav").volume(0.5).into(),
      SoundLayer::new("sounds/b.wav")
        .volume(0.5)
        .start(0.5)
        .skip(0.125)
        .end(0.75)
        .into(),
    ];
    Scene::new(layers).timing(Timing::new(1.0, cycle)).into()
  }

  /// Moves scenes on by `delta`, then has the sound system look at them
  fn tick(context: &TestContext, delta: Duration) {
    let ctx = context.sys_ctx();
    ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.on_tick(delta, &ctx));
    ctx
      .systems
      .with::<SoundSystem, _>(|sound| sound.on_tick(delta, &ctx));
  }

  /// `duration` to the nearest millisecond
  fn millis(duration: Duration) -> u32 {
    (duration.as_secs_f64() * 1000.0).round() as u32
  }

  /// The sounds asked to play since the last call
  fn sent_sfx(rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>) -> Vec<Sfx> {
    let mut sent = Vec::new();
    while let Ok(message) = rx.try_recv() {
      if let PlaySfx(sfx) = message {
        sent.push(sfx);
      }
    }
    sent
  }

  /// The sounds asked to play since the last call, each with its volume, skip, and length
  fn played(
    rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>,
  ) -> Vec<(String, f32, Duration, Option<Duration>)> {
    sent_sfx(rx)
      .into_iter()
      .map(|sfx| (sfx.key.into_owned(), sfx.volume, sfx.skip, sfx.length))
      .collect()
  }

  /// The volumes asked for since the last call
  fn volumes(rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>) -> Vec<Volumes> {
    let mut volumes = Vec::new();
    while let Ok(message) = rx.try_recv() {
      if let SetVolumes(sent) = message {
        volumes.push(sent);
      }
    }
    volumes
  }

  /// Sets `config` to `value`, and tells the sound system it changed
  fn set(context: &TestContext, config: &Config<u8>, value: u8) {
    let ctx = context.sys_ctx();
    ctx.config.set(config, value);
    ctx.systems.with::<SoundSystem, _>(|sound| {
      sound.on_event(&ConfigChanged(config.display().key), &ctx)
    });
  }

  #[test]
  fn where_the_music_is_reaches_scenes_after_the_speakers_delay() {
    // the state is the sound system's, so it's set from its own handle
    let mut sound = SoundSystem::new("test");
    let (clock_tx, clock_rx) = mpsc::unbounded_channel();
    sound.clock_rx = clock_rx;
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    let handle = context.insert_system(sound);
    let tick = |context: &TestContext, delta: Duration| {
      let ctx = context.svc_ctx().for_system(handle);
      ctx
        .systems
        .with::<SceneSystem, _>(|scenes| scenes.on_tick(delta, &ctx));
      ctx
        .systems
        .with::<SoundSystem, _>(|sound| sound.on_tick(delta, &ctx));
    };
    let start = std::time::Instant::now();
    let track = frontbox_scene::ClockedTrack {
      track: "music/theme.mp3".into(),
      position: 0.0,
      at: start,
      loop_start: 0.0,
      loop_end: 600.0,
      bpm: Some(120.0),
      first_beat: 0.0,
      followed_from: start,
      heard_until: None,
      fade_in: Duration::ZERO,
      fade_out: Duration::ZERO,
      analysis: None,
    };
    clock_tx
      .send(MusicClock {
        tracks: vec![track],
      })
      .unwrap();
    let mut player = ScenePlayer::new(scene(Cycle::Forever));
    player.start(&context.sys_ctx());
    tick(&context, Duration::ZERO);
    context.apply_states();
    let at = |context: &TestContext| context.sys_ctx().states.get::<MusicClock>().tracks[0].at;
    assert_eq!(at(&context), start);

    // each playback is given where it is
    tick(&context, Duration::ZERO);
    let music = context.sys_ctx().systems.with::<SceneSystem, _>(|scenes| {
      let (_, playback) = scenes.shown().next().unwrap();
      playback.moment().music.cloned()
    });
    assert_eq!(music.unwrap().unwrap().track, "music/theme.mp3");

    let delay = Duration::from_millis(100);
    {
      let ctx = context.svc_ctx().for_system(handle);
      ctx.config.set(&configs::SOUND_DELAY, delay);
      ctx.systems.with::<SoundSystem, _>(|sound| {
        sound.on_event(&ConfigChanged(configs::SOUND_DELAY.display().key), &ctx)
      });
    }
    context.apply_states();
    assert_eq!(at(&context), start + delay);
  }

  #[test]
  fn the_operators_volumes_are_sent_when_one_changes() {
    let (context, mut rx) = context();
    set(&context, &configs::VOLUME, 18);
    assert_eq!(
      volumes(&mut rx),
      [Volumes {
        all: Some(-4.0),
        ..Volumes::default()
      }]
    );

    set(&context, &configs::MUSIC_VOLUME, 19);
    set(&context, &configs::SFX_VOLUME, 0);
    set(&context, &configs::CALLOUT_VOLUME, 10);
    assert_eq!(
      volumes(&mut rx).last(),
      Some(&Volumes {
        all: Some(-4.0),
        music: Some(-2.0),
        callouts: Some(-20.0),
        sfx: None,
      })
    );
  }

  #[test]
  fn other_configs_send_no_volumes() {
    let (context, mut rx) = context();
    let ctx = context.sys_ctx();
    ctx.systems.with::<SoundSystem, _>(|sound| {
      sound.on_event(&ConfigChanged("turn_count"), &ctx)
    });
    assert_eq!(volumes(&mut rx), []);
  }

  #[test]
  fn a_scene_plays_each_sound_as_its_clock_passes_it() {
    let (context, mut rx) = context();
    let mut player = ScenePlayer::new(scene(Cycle::Once));
    player.start(&context.sys_ctx());

    tick(&context, Duration::ZERO);
    assert_eq!(
      played(&mut rx),
      [("sounds/a.wav".to_string(), 0.5, Duration::ZERO, None)]
    );
    tick(&context, Duration::from_millis(200));
    assert!(played(&mut rx).is_empty());
    tick(&context, Duration::from_millis(200));
    let sent = sent_sfx(&mut rx);
    assert_eq!(
      millis(sent[0].delay),
      100,
      "sent a tick ahead, to start when the clock gets to it"
    );
    assert_eq!(
      sent
        .into_iter()
        .map(|sfx| (sfx.key.into_owned(), sfx.volume, sfx.skip, sfx.length))
        .collect::<Vec<_>>(),
      [(
        "sounds/b.wav".to_string(),
        0.5,
        Duration::from_millis(125),
        Some(Duration::from_millis(250))
      )],
      "from partway in, cut off at its end"
    );
  }

  fn names(rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>) -> Vec<String> {
    played(rx).into_iter().map(|(sound, ..)| sound).collect()
  }

  #[test]
  fn a_line_said_by_a_scene_plays_it_once_its_turn_comes_and_is_over_with_it() {
    let (context, mut rx, reports) = reporting_context();
    let voice = Scene::new(vec![SoundLayer::new("sounds/a.wav").callout().into()])
      .timing(Timing::new(1.0, Cycle::Once));
    let scene = PlayableScene::completing(voice).unwrap();
    context.sys_ctx().systems.with::<SoundSystem, _>(|sound| {
      sound.play_callout("first");
      sound.play_callout(CalloutRequest::new("line").scene(scene.clone()));
    });
    let lines: Vec<u64> = std::iter::from_fn(|| rx.try_recv().ok())
      .filter_map(|message| match message {
        PlayCallout(request) => Some(request.line),
        _ => None,
      })
      .collect();
    assert_eq!(lines, [0, 1], "each line is numbered for the manager to report it by");

    // its turn comes, after a lead-in
    reports
      .send(LineReport::SceneStarting {
        line: 1,
        delay: Duration::from_millis(300),
        scene,
      })
      .unwrap();
    tick(&context, Duration::ZERO);
    assert!(sent_sfx(&mut rx).is_empty(), "not during the lead-in");
    std::thread::sleep(Duration::from_millis(300));
    tick(&context, Duration::ZERO);
    let sent = sent_sfx(&mut rx);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].callout, "its voice is a callout");

    tick(&context, Duration::from_millis(1100));
    tick(&context, Duration::ZERO);
    let ended: Vec<u64> = std::iter::from_fn(|| rx.try_recv().ok())
      .filter_map(|message| match message {
        SceneLineEnded(line) => Some(line),
        _ => None,
      })
      .collect();
    assert_eq!(ended, [1], "the line is over once its scene completes");

    reports
      .send(LineReport::Completed {
        line: 1,
        key: "line",
        played: true,
      })
      .unwrap();
    tick(&context, Duration::ZERO);
    let pending = context
      .sys_ctx()
      .systems
      .with::<SoundSystem, _>(|sound| sound.callouts_pending);
    assert_eq!(pending, Some(1), "the first line is still to be reported");
  }

  #[test]
  fn a_seek_doesnt_play_what_it_skipped() {
    let (context, mut rx) = context();
    let mut player = ScenePlayer::new(scene(Cycle::Once));
    player.start(&context.sys_ctx());
    player.seek(Duration::from_millis(700), &context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    assert!(names(&mut rx).is_empty(), "both sounds start before it");

    player.seek(Duration::from_millis(400), &context.sys_ctx());
    tick(&context, Duration::from_millis(200));
    assert_eq!(
      names(&mut rx),
      ["sounds/b.wav"],
      "played as it's passed again"
    );

    player.seek(Duration::ZERO, &context.sys_ctx());
    tick(&context, Duration::ZERO);
    assert_eq!(names(&mut rx), ["sounds/a.wav"], "back at the top");
  }

  #[test]
  fn a_paused_playback_plays_nothing_until_its_resumed() {
    let (context, mut rx) = context();
    let mut player = ScenePlayer::new(scene(Cycle::Once));
    player.start(&context.sys_ctx());
    player.pause(&context.sys_ctx());
    tick(&context, Duration::ZERO);
    player.seek(Duration::from_millis(450), &context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    assert!(names(&mut rx).is_empty());

    player.resume(&context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    assert_eq!(names(&mut rx), ["sounds/b.wav"]);
  }

  #[test]
  fn pausing_drops_the_sounds_sent_ahead_that_havent_started() {
    let (context, mut rx) = context();
    let mut player = ScenePlayer::new(scene(Cycle::Once));
    player.start(&context.sys_ctx());
    tick(&context, Duration::from_millis(400));
    assert_eq!(names(&mut rx), ["sounds/a.wav", "sounds/b.wav"], "b, ahead");

    player.pause(&context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    let mut cancelled = Vec::new();
    while let Ok(message) = rx.try_recv() {
      if let CancelPendingSfx(playback) = message {
        cancelled.push(playback);
      }
    }
    assert_eq!(cancelled.len(), 1);
  }

  #[test]
  fn each_cycle_plays_its_sounds_again() {
    let (context, mut rx) = context();
    ScenePlayer::new(scene(Cycle::Times(2))).start(&context.sys_ctx());
    for _ in 0..25 {
      tick(&context, Duration::from_millis(100));
    }
    let sounds: Vec<_> = played(&mut rx)
      .into_iter()
      .map(|(sound, ..)| sound)
      .collect();
    assert_eq!(
      sounds,
      [
        "sounds/a.wav",
        "sounds/b.wav",
        "sounds/a.wav",
        "sounds/b.wav"
      ]
    );
  }

  #[test]
  fn a_playback_shown_again_doesnt_start_over() {
    let (context, mut rx) = context();
    ScenePlayer::new(scene(Cycle::Forever)).start(&context.sys_ctx());
    tick(&context, Duration::from_millis(200));
    played(&mut rx);

    let ctx = context.sys_ctx();
    ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.on_event(&SystemDeactivated::new(ctx.id()), &ctx));
    tick(&context, Duration::from_millis(500));
    ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.on_event(&SystemReactivated::new(ctx.id()), &ctx));
    tick(&context, Duration::ZERO);
    assert!(played(&mut rx).is_empty());
  }

  #[test]
  fn a_sound_is_loaded_from_the_content_folder_once() {
    let (context, mut rx) = context();
    for _ in 0..2 {
      context.sys_ctx().systems.with::<SoundSystem, _>(|sound| {
        sound.play_from_content(Sfx::new("sounds/a.wav"))
      });
    }
    let mut loads = 0;
    while let Ok(message) = rx.try_recv() {
      if let PreloadPath(key, path) = message {
        assert_eq!(key.as_ref(), "sounds/a.wav");
        assert!(path.ends_with("sounds/a.wav") && path.is_file());
        loads += 1;
      }
    }
    assert_eq!(loads, 1);
  }

  #[test]
  fn a_sound_code_added_is_loaded_from_what_was_added_unless_a_file_replaces_it() {
    let (context, mut rx) = context();
    context.sys_ctx().systems.with::<SoundSystem, _>(|sound| {
      sound.play_sound("frontbox/sounds/added.mp3");
      sound.play_sound("sounds/b.wav");
      sound.play_sound("sounds/missing.wav");
    });
    let Ok(PreloadAdded(key, bytes)) = rx.try_recv() else {
      panic!("what code added is loaded");
    };
    assert_eq!(
      (key.as_ref(), &*bytes),
      ("frontbox/sounds/added.mp3", &b"added"[..])
    );
    assert!(matches!(rx.try_recv(), Ok(PlaySfx(..))));
    assert!(
      matches!(rx.try_recv(), Ok(PreloadPath(..))),
      "the file is used in its place"
    );
    assert!(matches!(rx.try_recv(), Ok(PlaySfx(..))));
    assert!(rx.try_recv().is_err(), "one that's nowhere isn't played");
  }

  #[test]
  fn a_stopped_playbacks_sounds_are_cut_off() {
    let (context, mut rx) = context();
    let mut player = ScenePlayer::new(scene(Cycle::Forever));
    player.start(&context.sys_ctx());
    tick(&context, Duration::ZERO);
    let Ok(PreloadPath(..)) = rx.try_recv() else {
      panic!("the sound is loaded first");
    };
    let Ok(PlaySfx(Sfx {
      scene: Some(SceneSound {
        playback: playing, ..
      }),
      ..
    })) = rx.try_recv()
    else {
      panic!("the sound says which playback plays it");
    };

    let ctx = context.sys_ctx();
    ctx.systems.with::<SoundSystem, _>(|sound| {
      sound.on_event(&ScenePlaybackStopped { playback: playing }, &ctx)
    });
    let Ok(StopPlaybackSfx(stopped)) = rx.try_recv() else {
      panic!("its sounds are cut off");
    };
    assert_eq!(stopped, playing);
  }

  /// The volume changes asked for since the last call, each with its layer and its points
  fn volume_changes(
    rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>,
  ) -> Vec<(usize, Vec<(Duration, f32)>)> {
    let mut changes = Vec::new();
    while let Ok(message) = rx.try_recv() {
      if let SetSceneSoundVolume(scene, points) = message {
        changes.push((scene.layer, points));
      }
    }
    changes
  }

  #[test]
  fn a_volume_that_moves_with_the_clock_is_sent_at_points_through_the_tick() {
    let (context, mut rx) = context();
    let scene = Scene::load(
      r#"Scene(
        version: 2,
        timing: (duration: 1.0, cycle: Once),
        layers: [
          Sound(
            sound: "sounds/a.wav",
            volume: Keyframes(keys: [(at: 0.0, value: 0.0), (at: 1.0, value: 1.0, curve: Linear)]),
          ),
        ],
      )"#,
    )
    .unwrap();
    ScenePlayer::new(PlayableScene::new(scene)).start(&context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    played(&mut rx);

    tick(&context, Duration::from_millis(100));
    let changes = volume_changes(&mut rx);
    let [(0, points)] = changes.as_slice() else {
      panic!("one change, to the layer: {changes:?}");
    };
    let points: Vec<_> = points
      .iter()
      .map(|(after, volume)| (millis(*after), (volume * 100.0).round() as u32))
      .collect();
    assert_eq!(points.len(), 11, "every 10ms: {points:?}");
    assert_eq!(points[0], (0, 20), "from where the clock is now");
    assert_eq!(points[10], (100, 30), "to where it'll be on the next tick");
  }

  #[test]
  fn a_playing_sound_follows_its_layers_volume() {
    let (context, mut rx) = context();
    let layers = vec![
      SoundLayer::new("sounds/a.wav").into(),
      SoundLayer::new("sounds/b.wav")
        .volume(frontbox_gfx::scene::Prop::Variable("level".into()))
        .into(),
    ];
    let scene: PlayableScene = Scene::new(layers)
      .timing(Timing::new(1.0, Cycle::Forever))
      .into();
    let mut player = ScenePlayer::new(scene.variable("level", 0.5));
    player.start(&context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    let started: Vec<_> = played(&mut rx).into_iter().map(|(_, volume, ..)| volume).collect();
    assert_eq!(started, [1.0, 0.5]);

    tick(&context, Duration::from_millis(100));
    assert_eq!(volume_changes(&mut rx), [], "nothing changed");

    player.set_variable("level", 0.25, &context.sys_ctx());
    tick(&context, Duration::from_millis(80));
    assert_eq!(
      volume_changes(&mut rx),
      [(
        1,
        vec![(Duration::ZERO, 0.25), (Duration::from_millis(80), 0.25)]
      )],
      "changed now, held through the tick, and only the layer that can change"
    );
  }

  #[test]
  fn a_layer_that_hasnt_played_sends_no_volume() {
    let (context, mut rx) = context();
    let layers = vec![
      SoundLayer::new("sounds/a.wav")
        .start(0.5)
        .volume(frontbox_gfx::scene::Prop::Variable("level".into()))
        .into(),
    ];
    let scene: PlayableScene = Scene::new(layers)
      .timing(Timing::new(1.0, Cycle::Once))
      .into();
    let mut player = ScenePlayer::new(scene);
    player.start(&context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    player.set_variable("level", 0.25, &context.sys_ctx());
    tick(&context, Duration::from_millis(100));
    assert_eq!(volume_changes(&mut rx), []);
  }

  #[test]
  fn music_is_played_by_its_name_in_the_music_folder() {
    let (context, mut rx) = context();
    context.sys_ctx().systems.with::<SoundSystem, _>(|sound| {
      sound.play_music("music/theme.mp3", Duration::from_secs(1));
      sound.play_music("music/missing.mp3", Duration::ZERO);
      sound.play_music("sounds/a.wav", Duration::ZERO);
    });
    let Ok(PlayMusic(track, crossfade, _)) = rx.try_recv() else {
      panic!("the track is played");
    };
    assert_eq!(track.name, "music/theme.mp3");
    assert!(matches!(&track.found, Found::File(path) if path.ends_with("music/theme.mp3")));
    assert_eq!(crossfade, Duration::from_secs(1));
    assert!(
      rx.try_recv().is_err(),
      "one that isn't there, or isn't in the music folder, isn't played"
    );
  }

  #[test]
  fn music_asked_for_before_spawning_waits_for_it() {
    let mut sound = SoundSystem::new("test");
    sound.play_music("music/theme.mp3", Duration::ZERO);
    assert_eq!(
      sound.music_on_spawn,
      Some(("music/theme.mp3".to_string(), Duration::ZERO, 0.0))
    );
    sound.stop_music(Duration::ZERO);
    assert_eq!(sound.music_on_spawn, None, "unless it's stopped first");
  }

  #[test]
  fn a_console_preview_plays_its_sound() {
    let (context, mut rx) = context();
    let ctx = context.sys_ctx();
    let preview = SoundPreviewRequested {
      sound: "sounds/b.wav".into(),
      volume: 0.25,
      skip: 0.25,
      length: Some(0.5),
      volumes: vec![(0.0, 0.25), (0.5, 1.0)],
    };
    ctx
      .systems
      .with::<SoundSystem, _>(|sound| sound.on_event(&preview, &ctx));
    let sent = sent_sfx(&mut rx);
    assert_eq!(
      sent[0].volumes,
      [(Duration::ZERO, 0.25), (Duration::from_millis(500), 1.0)],
      "with the volume it follows"
    );
    assert_eq!(
      sent
        .into_iter()
        .map(|sfx| (sfx.key.into_owned(), sfx.volume, sfx.skip, sfx.length))
        .collect::<Vec<_>>(),
      [(
        "sounds/b.wav".to_string(),
        0.25,
        Duration::from_millis(250),
        Some(Duration::from_millis(500))
      )]
    );
  }
}
