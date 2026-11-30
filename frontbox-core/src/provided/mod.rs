mod power_filter;
mod switch_combo;
mod switch_combo_system;
mod watchdog;

pub use power_filter::*;
pub use switch_combo::*;
pub use switch_combo_system::*;
pub use watchdog::*;

use crate::prelude::*;
use fast_protocol::PowerOutput;

/// Emitted by [`PowerFilterSystem`] when one of the power filter board's outputs loses its voltage, most likely to a
/// blown fuse. An output whose feed is cut (e.g. by a coin door interlock) reads the same.
#[derive(serde::Serialize, Event, Debug, Clone)]
pub struct FuseBlown {
  pub output: PowerOutput,
}

/// Emitted by [`PowerFilterSystem`] once every output of the power filter board has voltage again after a
/// [`FuseBlown`]
#[derive(serde::Serialize, Event, Debug, Clone)]
pub struct FusesRestored;
