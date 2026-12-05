//! Operator settings used by this crate's systems. They work without any setup, using their defaults until changed.
//! To let the operator change them, add them to a menu:
//!
//! ```rust,ignore
//! MenuSection::new("Sound").configs(frontbox_sound::configs::sound())
//! ```
//!
//! `frontbox-pinball` re-exports these from its own `configs`, so a pinball game writes `configs::VOLUME`.
//!
//! See [`frontbox_core::operator_config`] for how configs work.

use std::sync::LazyLock;

use frontbox_core::prelude::*;

/// The volume where sounds play as recorded, and the highest [`VOLUME`]
pub const MAX_VOLUME: u8 = 20;
/// The highest volume of music, callouts, or SFX: 20 dB louder than recorded, for sounds recorded quieter than the rest
pub const MAX_GROUP_VOLUME: u8 = 30;
/// How much louder each step is, in decibels
const DB_PER_STEP: f32 = 2.0;

/// How loud everything the `SoundSystem` plays is, from 0 (silent) to [`MAX_VOLUME`] (as recorded). Each step is
/// 2 dB, so a step down sounds about as much quieter wherever it's turned to. The volumes of music, callouts, and SFX
/// each turn their sounds up or down from this.
pub static VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  Config::new(
    "Volume",
    "How loud the machine is, from 0 (silent) to 20",
    MAX_VOLUME,
    Ranges::u8(0, MAX_VOLUME),
  )
  .key("volume")
});

/// How loud music is, on top of [`VOLUME`]. Steps as [`VOLUME`] does, from 0 (silent) through [`MAX_VOLUME`] (as
/// recorded) to [`MAX_GROUP_VOLUME`].
pub static MUSIC_VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  group_volume_config(
    "Music Volume",
    "How loud music is, from 0 (silent) to 30. 20 is as recorded, and above it is louder, which can clip.",
    "music_volume",
  )
});

/// How loud callouts are, on top of [`VOLUME`]. Steps as [`MUSIC_VOLUME`] does.
pub static CALLOUT_VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  group_volume_config(
    "Callout Volume",
    "How loud callouts are, from 0 (silent) to 30. 20 is as recorded, and above it is louder, which can clip.",
    "callout_volume",
  )
});

/// How loud SFX are, on top of [`VOLUME`]: every sound that isn't music or a callout, including scenes' sounds. Steps
/// as [`MUSIC_VOLUME`] does.
pub static SFX_VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  group_volume_config(
    "SFX Volume",
    "How loud sound effects are, from 0 (silent) to 30. 20 is as recorded, and above it is louder, which can clip.",
    "sfx_volume",
  )
});

/// How long the speakers take to play a sound after it's sent to them, so lights and displays that keep time with the
/// music's beats ([`MusicClock`](frontbox_scene::MusicClock)) do so with what's heard. Tuned by eye, with something
/// flashing on every beat of a track with a clear one: raise it while the flashes come before the beats.
pub static SOUND_DELAY: LazyLock<Config<Duration>> = LazyLock::new(|| {
  Config::new(
    "Sound Delay",
    "How long the speakers take to play a sound, so lights keep time with the music. Raise it while flashes come before the beat.",
    Duration::ZERO,
    Ranges::duration(0, 500).step(Duration::from_millis(5)),
  )
  .key("sound_delay")
});

/// Every volume, for a menu section
pub fn volumes() -> Vec<&'static ConfigDefinition> {
  vec![
    VOLUME.display(),
    MUSIC_VOLUME.display(),
    CALLOUT_VOLUME.display(),
    SFX_VOLUME.display(),
  ]
}

/// Every sound setting, for a menu section: the volumes, then [`SOUND_DELAY`]
pub fn sound() -> Vec<&'static ConfigDefinition> {
  let mut sound = volumes();
  sound.push(SOUND_DELAY.display());
  sound
}

/// A volume in decibels, where 0 is as recorded. `None` is silent.
pub(crate) fn volume_db(volume: u8) -> Option<f32> {
  (volume > 0).then(|| (f32::from(volume) - f32::from(MAX_VOLUME)) * DB_PER_STEP)
}

/// A volume of music, callouts, or SFX, as recorded until changed
fn group_volume_config(label: &'static str, desc: &'static str, key: &'static str) -> Config<u8> {
  Config::new(label, desc, MAX_VOLUME, Ranges::u8(0, MAX_GROUP_VOLUME)).key(key)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_top_volume_plays_as_recorded_and_zero_is_silent() {
    assert_eq!(volume_db(MAX_VOLUME), Some(0.0));
    assert_eq!(volume_db(MAX_VOLUME - 1), Some(-2.0));
    assert_eq!(volume_db(1), Some(-38.0));
    assert_eq!(volume_db(0), None);
  }

  #[test]
  fn a_group_volume_above_the_top_is_louder_than_recorded() {
    assert_eq!(volume_db(MAX_GROUP_VOLUME), Some(20.0));
    assert_eq!(CALLOUT_VOLUME.default(), MAX_VOLUME);
  }
}
