use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_gfx::scene::SoundAnalysis;
use frontbox_scene::{Completes, PlaybackId, PlayableScene};
use kira::sound::static_sound::StaticSoundData;

use crate::callout::CalloutRequest;
use crate::{Music, SoundKey, Track};

/// What [`SoundSystem`](crate::SoundSystem) sends the [`SoundManager`](super::SoundManager) to do
pub(crate) enum SoundManagerMessage {
  PreloadPath(SoundKey, PathBuf),
  PreloadEmbedded(SoundKey, &'static [u8]),
  /// A sound code added to the app's resources, as the contents a file of it would have
  PreloadAdded(SoundKey, Arc<[u8]>),
  PlaySfx(Sfx),
  /// Move the volume of the sounds a scene's sound layer is playing (or about to) through these points, in order, each
  /// a volume where 1.0 is as recorded at a time from now: in a line from each to the next, holding the last. Replaces
  /// the points sent before.
  SetSceneSoundVolume(SceneSound, Vec<(Duration, f32)>),
  /// Cut off the sounds a playback is still playing, and those it's about to
  StopPlaybackSfx(PlaybackId),
  /// Drop the sounds a playback is about to play that haven't started, as its clock stopped or was put somewhere else
  CancelPendingSfx(PlaybackId),
  PlayCallout(CalloutRequest),
  /// The scene saying a line, by the line's number, has completed or been stopped, so the line is over
  SceneLineEnded(u64),
  /// The operator's volumes
  SetVolumes(Volumes),
  /// A music track from seconds into it, crossfading into it and between its loops over the time given
  PlayMusic(MusicTrack, Duration, f64),
  StopMusic(Duration),
  /// Fade the music out over the time given, keeping where it was to pick up from
  PauseMusic(Duration),
  ResumeMusic,
}

/// What the [`SoundManager`](super::SoundManager) tells [`SoundSystem`](crate::SoundSystem) about the lines it says,
/// each by the number the system gave its request
pub(crate) enum LineReport {
  /// A line said by a scene is starting: the system plays the scene after `delay`, once the lead-in has played, and
  /// says when it's over with [`SceneLineEnded`](SoundManagerMessage::SceneLineEnded)
  SceneStarting {
    line: u64,
    delay: Duration,
    scene: PlayableScene<Completes>,
  },
  /// The line is done with, said or not
  Completed {
    line: u64,
    key: &'static str,
    played: bool,
  },
}

/// A music track by its name in the app's resources, where it was found, and what its track file says about it, with
/// the app's resources for finding its analysis
#[derive(Clone)]
pub(crate) struct MusicTrack {
  pub name: String,
  pub found: Found<Arc<[u8]>>,
  pub details: Arc<Track>,
  pub resources: Arc<Resources>,
}

impl MusicTrack {
  /// Reads and decodes it, which takes a while for a long track, along with its analysis when it has one that's of it
  /// as it is now
  pub fn load(&self) -> Result<(StaticSoundData, Option<Arc<SoundAnalysis>>), String> {
    let bytes: Arc<[u8]> = match &self.found {
      Found::File(path) => std::fs::read(path).map_err(|error| error.to_string())?.into(),
      Found::Added(bytes) => bytes.clone(),
    };
    let analysis = Music::current_analysis(&self.name, &bytes, &self.resources);
    let sound = StaticSoundData::from_cursor(Cursor::new(bytes)).map_err(|error| format!("{error:?}"))?;
    Ok((sound, analysis))
  }
}

/// A preloaded sound to play
#[derive(Debug, Clone)]
pub(crate) struct Sfx {
  pub key: SoundKey,
  /// 1.0 is as recorded
  pub volume: f32,
  /// How far into the sound to start from
  pub skip: Duration,
  /// How long it plays before it's cut off, or to its end
  pub length: Option<Duration>,
  /// How long from now it starts, as a scene's sound is sent before its time to start on the audio clock
  pub delay: Duration,
  /// For one that isn't a scene's, its volume at times after it starts, followed in a line from one to the next. A
  /// scene's follows its layer's, from [`SetSceneSoundVolume`](SoundManagerMessage::SetSceneSoundVolume).
  pub volumes: Vec<(Duration, f32)>,
  /// The scene's sound layer that plays it, if one does, so
  /// [`SetSceneSoundVolume`](SoundManagerMessage::SetSceneSoundVolume) can change its volume and
  /// [`StopPlaybackSfx`](SoundManagerMessage::StopPlaybackSfx) can cut it off
  pub scene: Option<SceneSound>,
  /// A voice rather than an effect: played at the callout volume, turning the music down while it plays
  pub callout: bool,
}

impl Sfx {
  /// The sound `key`, as recorded and all the way through, now
  pub fn new(key: impl Into<SoundKey>) -> Self {
    Self {
      key: key.into(),
      volume: 1.0,
      skip: Duration::ZERO,
      length: None,
      delay: Duration::ZERO,
      volumes: Vec::new(),
      scene: None,
      callout: false,
    }
  }
}

/// The sound layer of a scene's playback that plays a sound
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SceneSound {
  pub playback: PlaybackId,
  /// Its place among the scene's layers
  pub layer: usize,
}

/// The operator's volumes, each in decibels where 0 is as recorded. `None` is silent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Volumes {
  /// Of everything
  pub all: Option<f32>,
  pub music: Option<f32>,
  pub callouts: Option<f32>,
  pub sfx: Option<f32>,
}

impl Default for Volumes {
  /// As recorded
  fn default() -> Self {
    Self {
      all: Some(0.0),
      music: Some(0.0),
      callouts: Some(0.0),
      sfx: Some(0.0),
    }
  }
}
