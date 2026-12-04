use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_gfx::scene::SOUND_EXTENSIONS;
use ron::extensions::Extensions;
use ron::ser::PrettyConfig;
use serde::{Deserialize, Serialize};

/// Music tracks, kept in the content folder's `music` folder and named by their path in the content folder
/// (`music/district.mp3`). [`SoundSystem::play_music`](crate::SoundSystem::play_music) plays one by name.
///
/// Music is often kept out of the game's repository. The `music` folder can be a link to wherever it's kept, and it's
/// followed when tracks are listed.
///
/// A track can have a [`Track`] file beside it, with the same name ending in `.track` (`music/district.track`).
pub struct Music;

impl Resource for Music {
  type Item = Arc<[u8]>;
  const NAME: &'static str = "music track";
  const EXTENSIONS: &'static [&'static str] = &SOUND_EXTENSIONS;
  const FOLDER: &'static str = "music";
}

/// The [`Track`] files beside music tracks
pub struct Tracks;

impl Resource for Tracks {
  type Item = Arc<Track>;
  const NAME: &'static str = "track file";
  const EXTENSIONS: &'static [&'static str] = &["track"];
  const FOLDER: &'static str = "music";

  fn load(_name: &str, bytes: Vec<u8>) -> Result<Arc<Track>, String> {
    let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    Track::load(&text).map(Arc::new)
  }
}

/// What's known about a music track, from the file beside it with its name ending in `.track`. Everything is optional,
/// and a track without a file plays as if it had one with nothing in it. Times are in seconds into the track.
///
/// ```text
/// Track(
///   title: "Wonder",
///   artist: "INZO",
///   bpm: 128.0,
///   first_beat: 0.12,
///   loop_start: 15.0,
///   loop_end: 180.0,
///   gain: -2.0,
///   crossfade: 0.75,
/// )
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename = "Track")]
pub struct Track {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub title: Option<String>,
  /// Who made it: the artist or producer
  #[serde(skip_serializing_if = "Option::is_none")]
  pub artist: Option<String>,
  /// Beats a minute
  #[serde(skip_serializing_if = "Option::is_none")]
  pub bpm: Option<f64>,
  /// Where the first beat lands, which the beats [`bpm`](Self::bpm) counts are timed from
  #[serde(skip_serializing_if = "Option::is_none")]
  pub first_beat: Option<f64>,
  /// Where the loop goes back to when it reaches [`loop_end`](Self::loop_end). The start of the track without one.
  /// What comes before it, such as an intro, plays only the first time.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub loop_start: Option<f64>,
  /// Where the loop goes back to [`loop_start`](Self::loop_start). The end of the track without one. What comes after
  /// it, such as an outro, isn't played.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub loop_end: Option<f64>,
  /// Decibels to turn it up or down by, to even out tracks mastered louder or quieter than the rest
  #[serde(skip_serializing_if = "Option::is_none")]
  pub gain: Option<f32>,
  /// How long it crossfades in from music already playing, and between its loops, in place of the crossfade it's asked
  /// to play with
  #[serde(skip_serializing_if = "Option::is_none")]
  pub crossfade: Option<f64>,
}

impl Track {
  /// A track from its file's RON. Errors when it isn't one, or has times that can't be: a negative time, a loop end
  /// before its start, or a BPM that isn't more than 0.
  pub fn load(text: &str) -> Result<Self, String> {
    let track: Self = ron_options()
      .from_str(text)
      .map_err(|error| error.to_string())?;
    track.check()?;
    Ok(track)
  }

  /// Its file's RON, with what it leaves out not written, and `\n` line endings on every platform
  pub fn save(&self) -> Result<String, String> {
    let config = PrettyConfig::new()
      .indentor("  ")
      .new_line("\n")
      .struct_names(true)
      .extensions(Extensions::IMPLICIT_SOME);
    ron_options()
      .to_string_pretty(self, config)
      .map_err(|error| error.to_string())
  }

  /// The track for the music track named `music` (`music/district.mp3`): its file `music/district.track`, or one with
  /// nothing in it if there's no file. A file that can't be read is logged and left out.
  pub fn of(music: &str, resources: &Resources) -> Arc<Self> {
    let name = match music.rsplit_once('.') {
      Some((stem, _)) => format!("{stem}.track"),
      None => return Arc::default(),
    };
    match resources.get::<Tracks>(&name) {
      Ok(track) => track,
      Err(ResourceError::Missing { .. } | ResourceError::NoFolder { .. }) => Arc::default(),
      Err(error) => {
        log::error!(target: "frontbox::sound", "🎵 Playing '{music}' without its track file: {error}");
        Arc::default()
      }
    }
  }

  fn check(&self) -> Result<(), String> {
    let times = [
      ("first_beat", self.first_beat),
      ("loop_start", self.loop_start),
      ("loop_end", self.loop_end),
      ("crossfade", self.crossfade),
    ];
    if let Some((field, _)) = times
      .iter()
      .find(|(_, time)| time.is_some_and(|time| time.is_nan() || time < 0.0))
    {
      return Err(format!("{field} can't be less than 0"));
    }
    if let (Some(start), Some(end)) = (self.loop_start, self.loop_end)
      && (end.is_nan() || end <= start)
    {
      return Err("loop_end has to be after loop_start".into());
    }
    if self.bpm.is_some_and(|bpm| bpm.is_nan() || bpm <= 0.0) {
      return Err("bpm has to be more than 0".into());
    }
    Ok(())
  }
}

/// A field that's there is given as its value (`bpm: 128.0`), not `Some(128.0)`
fn ron_options() -> ron::Options {
  ron::Options::default().with_default_extension(Extensions::IMPLICIT_SOME)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_track_file_round_trips_through_ron() {
    let track = Track {
      title: Some("Wonder".into()),
      artist: Some("INZO".into()),
      bpm: Some(128.0),
      first_beat: Some(0.12),
      loop_start: Some(15.0),
      loop_end: Some(180.0),
      gain: Some(-2.0),
      crossfade: Some(0.75),
    };
    let written = track.save().unwrap();
    assert!(written.starts_with("Track("), "{written}");
    assert!(written.contains("bpm: 128.0"), "{written}");
    assert_eq!(Track::load(&written).unwrap(), track);
    let empty = Track::default().save().unwrap();
    assert_eq!(empty, "Track()");
  }

  #[test]
  fn everything_in_a_track_file_is_optional() {
    assert_eq!(Track::load("Track()").unwrap(), Track::default());
    assert_eq!(Track::load("(bpm: 90.0)").unwrap().bpm, Some(90.0));
  }

  #[test]
  fn a_track_file_with_times_that_cant_be_is_refused() {
    let refused = |text| Track::load(text).unwrap_err();
    assert!(refused("Track(loop_start: 10.0, loop_end: 5.0)").contains("loop_end"));
    assert!(refused("Track(first_beat: -1.0)").contains("first_beat"));
    assert!(refused("Track(bpm: 0.0)").contains("bpm"));
    assert!(refused("Track(loopstart: 1.0)").contains("loopstart"), "a misspelled field");
  }

  #[test]
  fn a_track_is_found_beside_its_music() {
    let folder = std::env::temp_dir().join(format!("frontbox-track-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("music")).unwrap();
    std::fs::write(folder.join("music/a.track"), "Track(title: \"A\")").unwrap();
    std::fs::write(folder.join("music/b.track"), "Track(bpm: -1.0)").unwrap();
    let resources = Resources::new(&folder);

    assert_eq!(Track::of("music/a.mp3", &resources).title.as_deref(), Some("A"));
    assert_eq!(*Track::of("music/b.mp3", &resources), Track::default(), "one that can't be read");
    assert_eq!(*Track::of("music/c.mp3", &resources), Track::default(), "one that isn't there");
    let _ = std::fs::remove_dir_all(folder);
  }
}
