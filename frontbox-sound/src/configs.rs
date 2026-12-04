//! Operator settings used by this crate's systems. They work without any setup, using their defaults until changed.
//! To let the operator change them, add them to a menu:
//!
//! ```rust,ignore
//! MenuSection::new("Sound").configs(frontbox_sound::configs::volumes())
//! ```
//!
//! `frontbox-pinball` re-exports these from its own `configs`, so a pinball game writes `configs::VOLUME`.
//!
//! See [`frontbox_core::operator_config`] for how configs work.

use std::sync::LazyLock;

use frontbox_core::prelude::*;

/// The highest volume, where sounds play as recorded
pub const MAX_VOLUME: u8 = 20;
/// How much quieter each step below [`MAX_VOLUME`] is, in decibels
const DB_PER_STEP: f32 = 2.0;

/// How loud everything the `SoundSystem` plays is, from 0 (silent) to [`MAX_VOLUME`] (as recorded). Each step is
/// 2 dB, so a step down sounds about as much quieter wherever it's turned to. The volumes of music, callouts, and SFX
/// turn each down further from this.
pub static VOLUME: LazyLock<Config<u8>> =
  LazyLock::new(|| volume_config("Volume", "How loud the machine is, from 0 (silent) to 20", "volume"));

/// How loud music is, under [`VOLUME`]. Steps as [`VOLUME`] does.
pub static MUSIC_VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  volume_config(
    "Music Volume",
    "How loud music is, from 0 (silent) to 20, under the machine's volume",
    "music_volume",
  )
});

/// How loud callouts are, under [`VOLUME`]. Steps as [`VOLUME`] does, down from the level the game mixes them at
/// (`SoundSystem::set_callout_volume`).
pub static CALLOUT_VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  volume_config(
    "Callout Volume",
    "How loud callouts are, from 0 (silent) to 20, under the machine's volume",
    "callout_volume",
  )
});

/// How loud SFX are, under [`VOLUME`]: every sound that isn't music or a callout, including scenes' sounds. Steps as
/// [`VOLUME`] does.
pub static SFX_VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  volume_config(
    "SFX Volume",
    "How loud sound effects are, from 0 (silent) to 20, under the machine's volume",
    "sfx_volume",
  )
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

/// A volume in decibels, where 0 is as recorded. `None` is silent.
pub(crate) fn volume_db(volume: u8) -> Option<f32> {
  (volume > 0).then(|| -f32::from(MAX_VOLUME.saturating_sub(volume)) * DB_PER_STEP)
}

fn volume_config(label: &'static str, desc: &'static str, key: &'static str) -> Config<u8> {
  Config::new(label, desc, MAX_VOLUME, Ranges::u8(0, MAX_VOLUME)).key(key)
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
}
