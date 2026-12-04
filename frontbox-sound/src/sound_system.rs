use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use frontbox_core::prelude::app_tracer::SoundPreviewRequested;
use frontbox_core::prelude::*;
use frontbox_scene::{PlaybackId, Scene, ScenePlaybackStopped, SceneSystem, Sounds};
use tokio::sync::mpsc;

use crate::callout::CalloutRequest;
use crate::sound_manager::SoundManagerMessage::*;
use crate::sound_manager::{
  MusicTrack, OutputDevice, SceneSound, SoundManager, SoundManagerMessage, Volumes,
};
use crate::{CalloutCompleted, Music, SoundKey, Track, configs};

pub struct SoundSystem {
  device_name: &'static str,
  tx: mpsc::UnboundedSender<SoundManagerMessage>,
  completed_rx: mpsc::UnboundedReceiver<CalloutCompleted>,
  /// The manager's ends of the channels, until the system spawns and knows which device to play on
  manager_channels: Option<(
    mpsc::UnboundedReceiver<SoundManagerMessage>,
    mpsc::UnboundedSender<CalloutCompleted>,
  )>,
  /// Lines asked for that haven't been reported done with
  callouts_pending: usize,
  /// The app's, where sounds are found by name. Until the system spawns, it's an empty one.
  resources: Arc<Resources>,
  /// Sounds from the app's resources that have been asked to load, by name
  content_loaded: HashSet<String>,
  /// Sounds from the app's resources asked for before the system spawned and had them
  load_on_spawn: Vec<String>,
  /// Music asked for before the system spawned and had the app's resources, and its crossfade
  music_on_spawn: Option<(String, Duration)>,
  /// The scene time each playback was at on the last tick, so each start it passes is played once
  playback_times: HashMap<PlaybackId, f32>,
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
    Self {
      device_name,
      tx,
      completed_rx,
      manager_channels: Some((rx, completed_tx)),
      callouts_pending: 0,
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
    let (rx, _) = sound.manager_channels.take().unwrap();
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
    self.play_from_content(name, 1.0, 0.0, None, None);
  }

  /// Play a pre-loaded wave file once all the way through
  pub fn play_sfx(&mut self, key: impl Into<SoundKey>) {
    let _ = self
      .tx
      .send(PlaySfx(key.into(), 1.0, Duration::ZERO, None, None));
  }

  /// Play the wave AND duck any music that is currently playing, then restore the music volume after the sound finishes.
  /// Lines play one at a time, and [`CalloutCompleted`] says when this one is done with.
  pub fn play_callout(&mut self, request: impl Into<CalloutRequest>) {
    self.callouts_pending += 1;
    let _ = self.tx.send(PlayCallout(request.into()));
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
    if self.manager_channels.is_some() {
      // the app's resources aren't known until it spawns
      self.music_on_spawn = Some((name.to_string(), crossfade));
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
        };
        let _ = self.tx.send(PlayMusic(track, crossfade));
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

  /// Play a sound from the app's resources at `volume`, from `skip` seconds in, and cut off after `length` seconds if
  /// given, loading it first if it hasn't been. `scene` is the scene's sound layer that plays it, if one does.
  fn play_from_content(
    &mut self,
    name: &str,
    volume: f32,
    skip: f32,
    length: Option<f32>,
    scene: Option<SceneSound>,
  ) {
    if self.load_from_content(name) {
      let length = length.map(|length| Duration::from_secs_f32(length.max(0.0)));
      let skip = Duration::from_secs_f32(skip.max(0.0));
      let _ = self.tx.send(PlaySfx(
        SoundKey::Owned(name.to_string()),
        volume,
        skip,
        length,
        scene,
      ));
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

  /// Play the sounds each playback shown has passed the start of since the last tick, and have those already playing
  /// ease to their layer's volume now over `tick`
  fn play_scenes(&mut self, tick: Duration, ctx: &SystemContext) {
    let Some(scenes) = ctx.systems.get::<SceneSystem>() else {
      self.playback_times.clear();
      self.scene_volumes.clear();
      return;
    };
    let mut started = Vec::new();
    let mut changed = Vec::new();
    for (id, playback) in scenes.shown() {
      // one that's paused plays nothing, and goes on from where it's resumed
      if playback.is_paused() {
        self.playback_times.remove(&id);
        continue;
      }
      let moment = playback.moment();
      let from = playback.played_from();
      let after = match self.playback_times.insert(id, moment.time) {
        Some(last) if (from..=moment.time).contains(&last) => Some(last),
        // its clock was put somewhere else since the last tick, so what it skipped isn't played
        _ if from > 0.0 => Some(from),
        // it has just started, or was put back at its top, so plays what's right at its top
        _ => None,
      };
      let scene = playback.scene();
      for start in scene.sounds_started(&moment, after) {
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
        ));
      }
      // only the layers that have played have sounds to change
      for (index, volume) in scene.sound_volumes(&moment) {
        let layer = SceneSound {
          playback: id,
          layer: index,
        };
        if let Some(last) = self.scene_volumes.get_mut(&layer)
          && *last != volume
        {
          *last = volume;
          changed.push((layer, volume));
        }
      }
    }
    // a paused playback keeps its time, so it doesn't play its top again when it's shown again
    self.playback_times.retain(|id, _| scenes.contains(*id));
    self
      .scene_volumes
      .retain(|layer, _| scenes.contains(layer.playback));
    drop(scenes);

    // started first, so a sound started this tick takes the change too
    for (layer, sound, volume, skip, length) in started {
      self.play_from_content(&sound, volume, skip, length, Some(layer));
    }
    for (layer, volume) in changed {
      let _ = self.tx.send(SetSceneSoundVolume(layer, volume, tick));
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
    let Some((rx, completed_tx)) = self.manager_channels.take() else {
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
    if let Some((name, crossfade)) = self.music_on_spawn.take() {
      self.play_music(&name, crossfade);
    }
    let device = match ctx.platform {
      PlatformKind::Hardware => OutputDevice::Named(self.device_name),
      PlatformKind::Virtual => OutputDevice::SystemDefault,
    };
    // On a thread of its own, as decoding a sound blocks for a while, a long track for seconds. On the app's runtime
    // that would hold up other tasks on the same worker, such as the machine's, which keeps the watchdog fed.
    let manager = SoundManager::new(device, rx, completed_tx);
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
    while let Ok(completed) = self.completed_rx.try_recv() {
      self.callouts_pending = self.callouts_pending.saturating_sub(1);
      ctx.emit(completed);
    }
    self.play_scenes(delta, ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(ConfigChanged(key)) = event.downcast_ref()
      && configs::volumes().iter().any(|volume| volume.key == *key)
    {
      self.send_volumes(ctx);
    } else if let Some(SoundPreviewRequested {
      sound,
      volume,
      skip,
      length,
    }) = event.downcast_ref::<SoundPreviewRequested>()
    {
      self.play_from_content(sound, *volume, *skip, *length, None);
    } else if let Some(ScenePlaybackStopped { playback }) = event.downcast_ref() {
      let _ = self.tx.send(StopPlaybackSfx(*playback));
    }
  }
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
    let mut sound = SoundSystem::new("test");
    let (rx, _) = sound.manager_channels.take().unwrap();
    let mut resources = Resources::new(content());
    resources.add::<Sounds>("frontbox/sounds/added.mp3", Arc::from(&b"added"[..]));
    resources.add::<Sounds>("sounds/b.wav", Arc::from(&b"replaced"[..]));
    sound.resources = Arc::new(resources);
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.insert_system(sound);
    (context, rx)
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

  /// The sounds asked to play since the last call
  fn played(
    rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>,
  ) -> Vec<(String, f32, Duration, Option<Duration>)> {
    let mut played = Vec::new();
    while let Ok(message) = rx.try_recv() {
      if let PlaySfx(key, volume, skip, length, _) = message {
        played.push((key.into_owned(), volume, skip, length));
      }
    }
    played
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
    tick(&context, Duration::from_millis(400));
    assert!(played(&mut rx).is_empty());
    tick(&context, Duration::from_millis(200));
    assert_eq!(
      played(&mut rx),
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
        sound.play_from_content("sounds/a.wav", 1.0, 0.0, None, None)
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
    let Ok(PlaySfx(.., Some(SceneSound {
      playback: playing, ..
    }))) = rx.try_recv()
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

  /// The volume changes asked for since the last call, each with its layer and how long it takes
  fn volume_changes(
    rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>,
  ) -> Vec<(usize, f32, Duration)> {
    let mut changes = Vec::new();
    while let Ok(message) = rx.try_recv() {
      if let SetSceneSoundVolume(scene, volume, over) = message {
        changes.push((scene.layer, volume, over));
      }
    }
    changes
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
      [(1, 0.25, Duration::from_millis(80))],
      "eased to over the tick, and only the layer that can change"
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
    let Ok(PlayMusic(track, crossfade)) = rx.try_recv() else {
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
      Some(("music/theme.mp3".to_string(), Duration::ZERO))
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
    };
    ctx
      .systems
      .with::<SoundSystem, _>(|sound| sound.on_event(&preview, &ctx));
    assert_eq!(
      played(&mut rx),
      [(
        "sounds/b.wav".to_string(),
        0.25,
        Duration::from_millis(250),
        Some(Duration::from_millis(500))
      )]
    );
  }
}
