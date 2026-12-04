use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_scene::PlaybackId;
use kira::sound::static_sound::StaticSoundData;

use crate::callout::CalloutRequest;
use crate::{SoundKey, Track};

/// What [`SoundSystem`](crate::SoundSystem) sends the [`SoundManager`](super::SoundManager) to do
pub(crate) enum SoundManagerMessage {
  PreloadPath(SoundKey, PathBuf),
  PreloadEmbedded(SoundKey, &'static [u8]),
  /// A sound code added to the app's resources, as the contents a file of it would have
  PreloadAdded(SoundKey, Arc<[u8]>),
  /// A preloaded sound, at a volume where 1.0 is as recorded, from a time into it, and cut off after a time if given.
  /// One a scene plays names its layer, so [`SetSceneSoundVolume`](Self::SetSceneSoundVolume) can change its volume
  /// and [`StopPlaybackSfx`](Self::StopPlaybackSfx) can cut it off.
  PlaySfx(
    SoundKey,
    f32,
    Duration,
    Option<Duration>,
    Option<SceneSound>,
  ),
  /// Ease the sounds a scene's sound layer is playing to a volume where 1.0 is as recorded, over the time given
  SetSceneSoundVolume(SceneSound, f32, Duration),
  /// Cut off the sounds a playback is still playing
  StopPlaybackSfx(PlaybackId),
  PlayCallout(CalloutRequest),
  /// The operator's volumes
  SetVolumes(Volumes),
  /// A music track, crossfading into it and between its loops over the time given
  PlayMusic(MusicTrack, Duration),
  StopMusic(Duration),
  /// Fade the music out over the time given, keeping where it was to pick up from
  PauseMusic(Duration),
  ResumeMusic,
}

/// A music track by its name in the app's resources, where it was found, and what its track file says about it
#[derive(Debug, Clone)]
pub(crate) struct MusicTrack {
  pub name: String,
  pub found: Found<Arc<[u8]>>,
  pub details: Arc<Track>,
}

impl MusicTrack {
  /// Reads and decodes it, which takes a while for a long track
  pub fn load(&self) -> Result<StaticSoundData, String> {
    let loaded = match &self.found {
      Found::File(path) => StaticSoundData::from_file(path),
      Found::Added(bytes) => StaticSoundData::from_cursor(Cursor::new(bytes.clone())),
    };
    loaded.map_err(|error| format!("{error:?}"))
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
