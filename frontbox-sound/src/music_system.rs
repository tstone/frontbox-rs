use std::sync::Arc;

use frontbox_core::prelude::app_tracer::{MusicAuditionEnded, MusicAuditionRequested};
use frontbox_core::prelude::*;
use frontbox_gfx::scene::{Value, VariableType};
use frontbox_scene::{Completes, PlayableScene, ScenePlayer, Sends, SentVariable};

use crate::{Music, SoundSystem, Track};

/// Holds the game's music: systems ask for a track with a priority, and the highest one asked for plays. When it's
/// released, the next one down crossfades back in, so a mode's music can sit over the base music of a turn, and a
/// multiball's over the mode's, without either knowing about the other.
///
/// A request is held for the system that made it, by its id, until it releases it or despawns. While that system is
/// inactive its request doesn't count, so when the operator menu takes the game, the game's music pauses where it was,
/// and picks up again when the game has it back.
///
/// What's playing is published as [`NowPlaying`]. [`SoundSystem`] plays it, and only this system should ask it to play
/// music, or the two disagree about what's playing.
///
/// Given a [`track_started_scene`](Self::track_started_scene), it plays that each time a track starts, sent who the
/// track is by, so a player sees what's playing.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # use frontbox_sound::*;
/// # fn example(ctx: &SystemContext) {
/// ctx.request_music("music/district.mp3", MusicPriority::MODE);
/// // later, the base music (or whatever else is asked for) comes back
/// ctx.release_music();
/// # }
/// ```
pub struct MusicSystem {
  /// Over a track's start, stop, or pause. A track's own `crossfade` is used instead to start it.
  fade: Duration,
  requests: Vec<MusicRequest>,
  /// Systems with a request that are inactive, so it doesn't count until they're active again
  inactive: Vec<u64>,
  /// Counts up with each request, so the newer of two at the same priority wins
  requested: u64,
  /// The track the sound system was last asked to play, and whether it's paused there
  playing: Option<String>,
  paused: bool,
  /// Set when a request changes, so what to play is worked out once on the next tick, after every change that frame.
  /// A game coming back makes each of its systems active in turn, and none of them should start playing on their own.
  changed: bool,
  /// Played each time a track starts
  track_started: Option<ScenePlayer<Completes>>,
  /// A track started since the last tick, to play `track_started` for
  started: bool,
  /// The app's, where tracks are found by name. Until the system spawns, it's an empty one.
  resources: Arc<Resources>,
  spawned: bool,
  /// A track someone wants to hear from a time, played over whatever's asked for
  audition: Option<MusicAudition>,
  /// Set as an audition ends, so the track it played gives way to what's asked for, or to silence
  audition_ended: bool,
}

impl MusicSystem {
  pub fn new() -> Self {
    Self {
      fade: Duration::from_millis(750),
      requests: Vec::new(),
      inactive: Vec::new(),
      requested: 0,
      playing: None,
      paused: false,
      changed: false,
      track_started: None,
      started: false,
      resources: Arc::default(),
      spawned: false,
      audition: None,
      audition_ended: false,
    }
  }

  /// How long music takes to fade in, out, or into other music. 750ms by default. A track's own `crossfade` in its
  /// [`Track`] file is used instead when it starts.
  pub fn fade(mut self, fade: Duration) -> Self {
    self.fade = fade;
    self
  }

  /// A scene to play each time a track starts, such as a band naming it along the bottom of the score. It's sent the
  /// track's `title` (its file name without one), `artist` (empty when its track file doesn't say), and `credit`, the
  /// two on one line (`INZO - Wonder`, or the title alone). A track starts when it takes over from another or from
  /// silence, not when it's paused and picks up again.
  pub fn track_started_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.track_started = Some(ScenePlayer::new(scene));
    self
  }

  /// Ask for the music track named `track` ([`Music`]), such as `music/district.mp3`, to play while this is the
  /// highest request. `requester` is the asking system's id (`ctx.id()`), which holds one request: asking again
  /// replaces it. Of two at the same priority, the newer one plays.
  pub fn request(&mut self, requester: u64, track: &str, priority: MusicPriority) {
    if self.spawned && !self.is_music(track) {
      return;
    }
    self.requests.retain(|request| request.requester != requester);
    self.requested += 1;
    self.requests.push(MusicRequest {
      requester,
      track: track.to_string(),
      priority,
      order: self.requested,
    });
    self.changed = true;
  }

  /// Drop the request of the system with id `requester`, if it has one
  pub fn release(&mut self, requester: u64) {
    let count = self.requests.len();
    self.requests.retain(|request| request.requester != requester);
    self.changed |= self.requests.len() != count;
  }

  /// The track that's playing, or paused, if there is one
  pub fn playing(&self) -> Option<&str> {
    self.playing.as_deref()
  }

  /// Plays `track` from `from` seconds in, over whatever music is asked for, until [`end_audition`](Self::end_audition).
  /// It's for a tool that lets someone hear part of a track at a time of their choosing, such as the console's
  /// editors; a game asks with [`request`](Self::request). Asking again plays it from there instead. Requests made
  /// meanwhile are kept, and what's asked for plays from its start once the audition ends.
  pub fn audition(&mut self, track: &str, from: f64) {
    if self.spawned && !self.is_music(track) {
      return;
    }
    self.audition = Some(MusicAudition {
      track: track.to_string(),
      from,
      sent: false,
    });
    self.changed = true;
  }

  /// Ends [`audition`](Self::audition), going back to the music asked for, or to silence. Nothing happens without one.
  pub fn end_audition(&mut self) {
    if self.audition.take().is_some() {
      self.audition_ended = true;
      self.changed = true;
    }
  }

  /// The track [`audition`](Self::audition) is playing, if it is
  pub fn auditioning(&self) -> Option<&str> {
    self.audition.as_ref().map(|audition| audition.track.as_str())
  }

  /// Whether `track` is music that can be played, logging why when it isn't
  fn is_music(&self, track: &str) -> bool {
    match self.resources.find::<Music>(track) {
      Ok(_) => true,
      Err(err) => {
        log::error!(target: "frontbox::sound", "🎵 Can't ask for music: {}", err);
        false
      }
    }
  }

  /// The highest request, of those whose system is active when `active_only`
  fn highest(&self, active_only: bool) -> Option<&MusicRequest> {
    self
      .requests
      .iter()
      .filter(|request| !active_only || !self.inactive.contains(&request.requester))
      .max_by_key(|request| (request.priority, request.order))
  }

  /// Has the sound system play the highest request, pause when every request's system is inactive, or stop when there
  /// are none. An audition plays over all of them.
  fn play_highest(&mut self, ctx: &SystemContext) {
    let Some(mut sound) = ctx.systems.get::<SoundSystem>() else {
      return;
    };
    if let Some(audition) = &mut self.audition {
      if !std::mem::replace(&mut audition.sent, true) {
        log::info!(target: "frontbox::sound", "🎵 Auditioning {} from {:.1}s", audition.track, audition.from);
        // music paused where it was would only start once resumed
        if self.paused {
          sound.resume_music();
          self.paused = false;
        }
        sound.play_music_from(&audition.track, self.fade, audition.from);
      }
      return;
    }
    if std::mem::take(&mut self.audition_ended) {
      log::info!(target: "frontbox::sound", "🎵 The audition ended");
      if self.highest(true).is_none() {
        sound.stop_music(self.fade);
      }
      // what's asked for plays again, even the track that was playing before
      self.playing = None;
    }
    let wanted = self.highest(true).map(|request| request.track.clone());
    match wanted {
      Some(track) => {
        if self.playing.as_ref() != Some(&track) {
          log::info!(target: "frontbox::sound", "🎵 Playing {}", track);
          // while paused, it waits to be resumed below, and starts from its beginning
          sound.play_music(&track, self.fade);
          self.playing = Some(track);
          self.started = true;
        }
        if self.paused {
          sound.resume_music();
          self.paused = false;
        }
      }
      None if self.highest(false).is_some() => {
        if self.playing.is_some() && !self.paused {
          sound.pause_music(self.fade);
          self.paused = true;
        }
      }
      None => {
        if self.playing.take().is_some() {
          sound.stop_music(self.fade);
        }
        if self.paused {
          // nothing's left to resume, but music asked for next shouldn't wait for it
          sound.resume_music();
          self.paused = false;
        }
      }
    }
  }

  fn publish(&self, ctx: &SystemContext) {
    let playing = self.playing.as_ref().map(|name| {
      let track = Track::of(name, &self.resources);
      PlayingTrack {
        name: name.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        paused: self.paused,
      }
    });
    let now_playing = NowPlaying(playing);
    if ctx.states.get::<NowPlaying>() != now_playing {
      ctx.states.set(now_playing);
    }
  }

  /// Plays the track started scene for the track that just started
  fn show_started(&mut self, ctx: &SystemContext) {
    let (Some(name), Some(player)) = (&self.playing, &mut self.track_started) else {
      return;
    };
    for (variable, value) in credit_variables(name, &Track::of(name, &self.resources)) {
      player.set_variable(variable, value, ctx);
    }
    player.restart(ctx);
  }
}

/// What the track started scene is sent for the track `name`
fn credit_variables(name: &str, track: &Track) -> Vec<(&'static str, Value)> {
  let title = track.title.clone().unwrap_or_else(|| file_title(name));
  let artist = track.artist.clone().unwrap_or_default();
  let credit = match artist.is_empty() {
    true => title.clone(),
    false => format!("{artist} - {title}"),
  };
  vec![
    ("title", Value::from(title.as_str())),
    ("artist", Value::from(artist.as_str())),
    ("credit", Value::from(credit.as_str())),
  ]
}

/// `music/district.mp3` as `district`
pub(crate) fn file_title(name: &str) -> String {
  std::path::Path::new(name)
    .file_stem()
    .map(|stem| stem.to_string_lossy().into_owned())
    .unwrap_or_else(|| name.to_string())
}

const TRACK_STARTED_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "title",
      sent_as: VariableType::Text,
      values: &[],
      about: "The track's title, or its file name without one",
    },
    SentVariable {
      name: "artist",
      sent_as: VariableType::Text,
      values: &[],
      about: "Who made the track. Empty when its track file doesn't say.",
    },
    SentVariable {
      name: "credit",
      sent_as: VariableType::Text,
      values: &[],
      about: "The artist and title on one line, e.g. INZO - Wonder, or the title alone without an artist",
    },
  ],
};

impl Default for MusicSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for MusicSystem {
  fn description() -> Option<&'static str> {
    Some("Plays the highest priority music asked for")
  }

  fn requires(requires: &mut Requires<Self>) {
    requires.system::<SoundSystem>();
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.resources = ctx.resources.clone();
    self.spawned = true;
    if let Some(player) = &self.track_started {
      TRACK_STARTED_SENDS
        .log_mismatches("MusicSystem's track started scene", player.scene().scene());
    }
    // asked for before the app's resources were known
    let requests = std::mem::take(&mut self.requests);
    self.requests = requests
      .into_iter()
      .filter(|request| self.is_music(&request.track))
      .collect();
    self.changed = true;
  }

  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    if std::mem::take(&mut self.changed) {
      self.play_highest(ctx);
      self.publish(ctx);
      if std::mem::take(&mut self.started) {
        self.show_started(ctx);
      }
    }
  }

  fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
    if let Some(SystemDeactivated { id }) = event.downcast_ref() {
      if !self.inactive.contains(id) {
        self.inactive.push(*id);
      }
      self.changed |= self.requests.iter().any(|request| request.requester == *id);
    } else if let Some(SystemReactivated { id }) = event.downcast_ref() {
      self.inactive.retain(|inactive| inactive != id);
      self.changed |= self.requests.iter().any(|request| request.requester == *id);
    } else if let Some(SystemDespawned { id }) = event.downcast_ref() {
      self.inactive.retain(|inactive| inactive != id);
      self.release(*id);
    } else if let Some(MusicAuditionRequested { track, from }) = event.downcast_ref() {
      self.audition(track, *from);
    } else if event.downcast_ref::<MusicAuditionEnded>().is_some() {
      self.end_audition();
    }
  }
}

/// How much a music request matters: the highest one asked for plays. The constants are the usual steps, with room
/// between them for a game's own (`MusicPriority(120)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MusicPriority(pub u8);

impl MusicPriority {
  /// Music under everything else, such as a turn's
  pub const BASE: Self = Self(0);
  pub const MODE: Self = Self(100);
  pub const MULTIBALL: Self = Self(150);
  pub const WIZARD: Self = Self(200);
  /// Over the game altogether, such as a jukebox playing tracks on their own
  pub const OVERRIDE: Self = Self(u8::MAX);
}

/// The music playing, set by [`MusicSystem`]. `None` while there's none. Read it with `ctx.states.get::<NowPlaying>()`,
/// or watch `StateChanged<NowPlaying>`.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq)]
pub struct NowPlaying(pub Option<PlayingTrack>);

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct PlayingTrack {
  /// Its name as music ([`Music`]), such as `music/district.mp3`
  pub name: String,
  /// From its [`Track`] file, when it says
  pub title: Option<String>,
  pub artist: Option<String>,
  /// Every system asking for music is inactive, so it's stopped where it was to pick up again
  pub paused: bool,
}

/// A system's request for a track
struct MusicRequest {
  requester: u64,
  track: String,
  priority: MusicPriority,
  order: u64,
}

/// A track to hear from a time, over the music asked for
struct MusicAudition {
  track: String,
  /// Seconds into the track
  from: f64,
  /// Whether the sound system has been asked to play it
  sent: bool,
}

#[cfg(test)]
mod tests {
  use tokio::sync::mpsc;

  use super::*;
  use crate::sound_manager::SoundManagerMessage;

  const REQUESTER: u64 = 1;
  const OTHER: u64 = 2;

  /// A music system and a sound system as if spawned, on a content folder of their own with three tracks, one of them
  /// with a track file. Gives back the sound manager's end of the channel, to see what it's asked for.
  fn context() -> (Fixture, mpsc::UnboundedReceiver<SoundManagerMessage>) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("frontbox-music-{}-{id}", std::process::id()));
    std::fs::create_dir_all(folder.join("music")).unwrap();
    for name in ["music/base.mp3", "music/mode.mp3", "music/multiball.mp3"] {
      std::fs::write(folder.join(name), b"").unwrap();
    }
    std::fs::write(
      folder.join("music/mode.track"),
      "Track(title: \"District\", artist: \"Someone\")",
    )
    .unwrap();

    let mut context = TestContext::default();
    context.set_resources(Resources::new(&folder));
    let resources = context.sys_ctx().resources.clone();
    let (sound, rx) = SoundSystem::spawned_for_test(resources);
    context.insert_system(sound);
    let handle = context.insert_system(MusicSystem::new());
    let fixture = Fixture { context, handle };
    with_music(&fixture, |music, ctx| music.on_spawn(ctx));
    (fixture, rx)
  }

  /// The systems, and the music system's handle, which its state is set as
  struct Fixture {
    context: TestContext,
    handle: SystemHandle,
  }

  fn with_music(fixture: &Fixture, f: impl FnOnce(&mut MusicSystem, &SystemContext)) {
    let ctx = fixture.context.svc_ctx().for_system(fixture.handle);
    ctx.systems.with::<MusicSystem, _>(|music| f(music, &ctx));
  }

  fn tick(fixture: &mut Fixture) {
    with_music(fixture, |music, ctx| music.on_tick(Duration::ZERO, ctx));
    fixture.context.apply_states();
  }

  fn event(fixture: &Fixture, event: impl Event) {
    with_music(fixture, |music, ctx| music.on_event(&event, ctx));
  }

  fn now_playing(fixture: &Fixture) -> NowPlaying {
    fixture.context.sys_ctx().states.get::<NowPlaying>()
  }

  /// What the sound manager was asked to do with music since last time
  fn sent(rx: &mut mpsc::UnboundedReceiver<SoundManagerMessage>) -> Vec<String> {
    let mut sent = Vec::new();
    while let Ok(message) = rx.try_recv() {
      sent.push(match message {
        SoundManagerMessage::PlayMusic(track, _, 0.0) => format!("play {}", track.name),
        SoundManagerMessage::PlayMusic(track, _, from) => format!("play {} from {from}", track.name),
        SoundManagerMessage::PauseMusic(_) => "pause".into(),
        SoundManagerMessage::ResumeMusic => "resume".into(),
        SoundManagerMessage::StopMusic(_) => "stop".into(),
        _ => continue,
      });
    }
    sent
  }

  #[test]
  fn the_highest_request_plays_and_the_next_comes_back_when_its_released() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| {
      music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE);
      music.request(OTHER, "music/mode.mp3", MusicPriority::MODE);
    });
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/mode.mp3"], "worked out once, for every change that frame");

    with_music(&context, |music, _| music.release(OTHER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/base.mp3"]);

    with_music(&context, |music, _| music.release(REQUESTER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["stop"]);
  }

  #[test]
  fn an_audition_plays_over_what_is_asked_for_until_it_ends() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE));
    tick(&mut context);
    sent(&mut rx);

    with_music(&context, |music, _| music.audition("music/mode.mp3", 12.5));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/mode.mp3 from 12.5"]);

    // a request meanwhile waits for the audition to end
    with_music(&context, |music, _| music.request(OTHER, "music/mode.mp3", MusicPriority::MODE));
    tick(&mut context);
    assert_eq!(sent(&mut rx), Vec::<String>::new());

    with_music(&context, |music, _| music.end_audition());
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/mode.mp3"], "from its start");
  }

  #[test]
  fn an_audition_with_nothing_asked_for_goes_back_to_silence() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| music.audition("music/base.mp3", 3.0));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/base.mp3 from 3"]);
    with_music(&context, |music, _| music.audition("music/base.mp3", 8.0));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/base.mp3 from 8"], "asked again, it moves");

    with_music(&context, |music, _| music.end_audition());
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["stop"]);
  }

  #[test]
  fn a_lower_request_doesnt_replace_a_higher_one_and_the_newer_of_two_equal_ones_plays() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| music.request(REQUESTER, "music/mode.mp3", MusicPriority::MODE));
    tick(&mut context);
    sent(&mut rx);

    with_music(&context, |music, _| music.request(OTHER, "music/multiball.mp3", MusicPriority(90)));
    tick(&mut context);
    assert!(sent(&mut rx).is_empty(), "a multiball asking for less than the mode leaves the mode's music on");

    with_music(&context, |music, _| music.request(OTHER, "music/multiball.mp3", MusicPriority::MODE));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/multiball.mp3"]);
  }

  #[test]
  fn asking_again_replaces_the_systems_own_request() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| {
      music.request(REQUESTER, "music/mode.mp3", MusicPriority::MODE);
      music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE);
    });
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/base.mp3"]);
  }

  #[test]
  fn music_pauses_while_the_systems_asking_for_it_are_inactive() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| {
      music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE);
      music.request(OTHER, "music/mode.mp3", MusicPriority::MODE);
    });
    tick(&mut context);
    sent(&mut rx);

    event(&context, SystemDeactivated::new(OTHER));
    event(&context, SystemDeactivated::new(REQUESTER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["pause"]);
    assert!(now_playing(&context).0.unwrap().paused);

    // the base coming back first doesn't start its own music for a moment
    event(&context, SystemReactivated::new(REQUESTER));
    event(&context, SystemReactivated::new(OTHER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["resume"], "picks up where it was");
  }

  #[test]
  fn an_inactive_systems_request_gives_way_to_an_active_one() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| {
      music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE);
      music.request(OTHER, "music/mode.mp3", MusicPriority::MODE);
    });
    tick(&mut context);
    sent(&mut rx);

    event(&context, SystemDeactivated::new(OTHER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/base.mp3"]);
  }

  #[test]
  fn a_despawned_systems_request_is_dropped() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE));
    tick(&mut context);
    sent(&mut rx);

    event(&context, SystemDeactivated::new(REQUESTER));
    event(&context, SystemDespawned::new(REQUESTER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["stop"]);
    assert_eq!(now_playing(&context), NowPlaying(None));
  }

  #[test]
  fn stopping_while_paused_lets_the_next_music_play_straight_away() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE));
    tick(&mut context);
    event(&context, SystemDeactivated::new(REQUESTER));
    tick(&mut context);
    sent(&mut rx);

    with_music(&context, |music, _| music.release(REQUESTER));
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["stop", "resume"]);
  }

  #[test]
  fn music_that_isnt_there_isnt_asked_for() {
    let (mut context, mut rx) = context();
    with_music(&context, |music, _| {
      music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE);
      music.request(OTHER, "music/missing.mp3", MusicPriority::MODE);
    });
    tick(&mut context);
    assert_eq!(sent(&mut rx), ["play music/base.mp3"]);
  }

  #[test]
  fn whats_playing_is_published_with_its_track_files_title() {
    let (mut context, _rx) = context();
    with_music(&context, |music, _| music.request(REQUESTER, "music/mode.mp3", MusicPriority::MODE));
    tick(&mut context);
    assert_eq!(
      now_playing(&context),
      NowPlaying(Some(PlayingTrack {
        name: "music/mode.mp3".into(),
        title: Some("District".into()),
        artist: Some("Someone".into()),
        paused: false,
      }))
    );
  }
  /// Whether the track started scene has been started, stopping it so the next start can be seen
  fn take_started(fixture: &Fixture) -> bool {
    let mut started = false;
    with_music(fixture, |music, ctx| {
      let player = music.track_started.as_mut().unwrap();
      started = player.is_started();
      player.stop(ctx);
    });
    started
  }

  #[test]
  fn the_track_started_scene_plays_when_a_track_takes_over_and_not_when_one_picks_up_again() {
    let (mut context, _rx) = context();
    let scene = frontbox_scene::Scene::load(
      "Scene(version: 2, timing: (duration: 1.0, cycle: Once), layers: [])",
    )
    .unwrap();
    with_music(&context, |music, _| {
      music.track_started = Some(ScenePlayer::new(PlayableScene::completing(scene).unwrap()));
      music.request(REQUESTER, "music/base.mp3", MusicPriority::BASE);
    });
    tick(&mut context);
    assert!(take_started(&context));

    event(&context, SystemDeactivated::new(REQUESTER));
    tick(&mut context);
    event(&context, SystemReactivated::new(REQUESTER));
    tick(&mut context);
    assert!(!take_started(&context), "paused and resumed");

    with_music(&context, |music, _| music.request(OTHER, "music/mode.mp3", MusicPriority::MODE));
    tick(&mut context);
    assert!(take_started(&context));
    with_music(&context, |music, _| music.release(OTHER));
    tick(&mut context);
    assert!(take_started(&context), "the base music coming back");
  }

  #[test]
  fn the_track_started_scene_is_sent_who_the_track_is_by() {
    let (context, _rx) = context();
    let resources = context.context.sys_ctx().resources.clone();
    let sent = |name: &str| credit_variables(name, &Track::of(name, &resources));

    let mode = sent("music/mode.mp3");
    assert_eq!(mode[0], ("title", Value::from("District")));
    assert_eq!(mode[1], ("artist", Value::from("Someone")));
    assert_eq!(mode[2], ("credit", Value::from("Someone - District")));

    let base = sent("music/base.mp3");
    assert_eq!(base[0], ("title", Value::from("base")));
    assert_eq!(base[1], ("artist", Value::from("")));
    assert_eq!(base[2], ("credit", Value::from("base")));
  }
}
