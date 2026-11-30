//! Commands for the FAST Smart Power Filter Board (FP-PWR-0007). It isn't on the expansion network: it's reached
//! through a breakout of an expansion board with [`OpenPassthroughCommand`](crate::OpenPassthroughCommand), and these
//! are sent while the passthrough is open.
//!
//! FAST hasn't documented these yet. What's here comes from FAST's developers, who say the format of `IV` is likely to
//! change.

mod power_output;
mod read_fuses;
mod read_voltages;

pub mod prelude {
  pub use crate::power_filter::power_output::*;
  pub use crate::power_filter::read_fuses::*;
  pub use crate::power_filter::read_voltages::*;
}
