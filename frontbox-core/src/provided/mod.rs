mod dependency_check;
mod power_filter;
mod switch_combo;
mod switch_combo_system;
mod watchdog;

pub use dependency_check::*;
pub use power_filter::*;
pub use switch_combo::*;
pub use switch_combo_system::*;
pub use watchdog::*;

use crate::machine::PowerFilterReading;
use crate::prelude::*;
use fast_protocol::PowerOutput;

/// Emitted by [`PowerFilterSystem`] when an output of a power filter board loses its voltage, most likely to a blown
/// fuse. An output whose feed is cut (e.g. by a coin door interlock) reads the same.
#[derive(serde::Serialize, Event, Debug, Clone)]
pub struct FuseBlown {
  /// Where the board is: the expansion board and the breakout on it
  pub address: ExpAddress,
  pub output: PowerOutput,
}

/// Emitted by [`PowerFilterSystem`] once every output of every power filter board has voltage again after a
/// [`FuseBlown`]
#[derive(serde::Serialize, Event, Debug, Clone)]
pub struct FusesRestored;

/// What each power filter board in the hardware definition last reported, set by [`PowerFilterSystem`]. Read it with
/// `ctx.states.get::<PowerFilters>()`, or watch `StateChanged<PowerFilters>`. With no boards wired, it's never set and
/// lists none.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PowerFilters {
  /// In the order of the hardware definition
  pub boards: Vec<PowerFilterStatus>,
}

/// What a power filter board last reported
#[derive(Serialize, Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PowerFilterStatus {
  /// Where the board is: the expansion board and the breakout on it
  pub address: ExpAddress,
  /// Its last reading. None until it first answers.
  pub reading: Option<PowerFilterReading>,
  /// Whether it answered its last read. After a few reads it doesn't answer, it isn't read again until the machine
  /// reconnects or the console asks for a read.
  pub answering: bool,
}

/// Each system that needs another (see [`System::requires`]) that isn't running where it can find it, set by
/// [`DependencyCheckSystem`] once systems have spawned. Empty while nothing is missing. Read it with
/// `ctx.states.get::<MissingDependencies>()`, or watch `StateChanged<MissingDependencies>`.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MissingDependencies(pub Vec<MissingDependency>);

/// A system that needs another that isn't running where it can find it
#[derive(Serialize, Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MissingDependency {
  /// The name of the system that needs it
  pub system: &'static str,
  pub system_id: u64,
  /// The name of the type it needs, or the trait (`dyn frontbox_pinball::BallManager`)
  pub dependency: &'static str,
}
