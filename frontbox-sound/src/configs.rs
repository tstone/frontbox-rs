//! Operator settings used by this crate's systems. They work without any setup, using their defaults until changed.
//! To let the operator change them, add them to a menu:
//!
//! ```rust,ignore
//! MenuSection::new("Sound").configs(vec![frontbox_sound::configs::VOLUME.display()])
//! ```
//!
//! `frontbox-pinball` re-exports these from its own `configs`, so a pinball game writes `configs::VOLUME`.
//!
//! See [`frontbox_core::operator_config`] for how configs work.

use std::sync::LazyLock;

use frontbox_core::prelude::*;

/// The highest [`VOLUME`], where sounds play as recorded
pub const MAX_VOLUME: u8 = 20;
/// How much quieter each step below [`MAX_VOLUME`] is, in decibels
const DB_PER_STEP: f32 = 2.0;

/// How loud everything the `SoundSystem` plays is, from 0 (silent) to [`MAX_VOLUME`] (as recorded). Each step is
/// 2 dB, so a step down sounds about as much quieter wherever it's turned to.
pub static VOLUME: LazyLock<Config<u8>> = LazyLock::new(|| {
  Config::new(
    "Volume",
    "How loud the machine is, from 0 (silent) to 20",
    MAX_VOLUME,
    Ranges::u8(0, MAX_VOLUME),
  )
  .key("volume")
});

/// [`VOLUME`] in decibels, where 0 is as recorded. `None` is silent.
pub(crate) fn volume_db(volume: u8) -> Option<f32> {
  (volume > 0).then(|| -f32::from(MAX_VOLUME.saturating_sub(volume)) * DB_PER_STEP)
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
