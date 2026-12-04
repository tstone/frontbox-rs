//! # Machine
//!
//! <div class="warning">Stability Level: High</div>
//!
//! Machine handles all the interactions with the FAST mainboard (e.g. Neuron) and the hardware connected to it. This allows operations like activating and deactivating coils, setting LED state, etc.
//!
//! [`MachineSystem`] itself is actually a special [system](mod@crate::systems) automatically launched by the framework. It can be interacted with as a service, but the common actions are on the context: `ctx.drivers` ([`ContextDrivers`]), `ctx.switches` ([`ContextSwitches`]), and `ctx.lights` ([`ContextLights`]).
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! # fn example(ctx: &SystemContext) {
//! # let driver = "example_coil";
//! # let mode = DeactivationMode::Disabled;
//! // short hand
//! ctx.drivers.deactivate(driver, mode);
//!
//! # let mode = DeactivationMode::Disabled;
//! // long hand
//! ctx.systems.expect::<MachineSystem>()
//!   .deactivate_driver(driver, mode, ctx.into());
//! # }
//! ```

mod color_tables;
mod context_hardware;
mod driver_triggers;
mod events;
mod fast_codec;
mod machine;
pub mod machine_metrics;
mod machine_system;
pub(crate) mod neuron;
mod power_filter_reading;
pub(crate) mod serial_interface;
pub(crate) mod vm; // virtual

use fast_protocol::{DriverConfig, DriverTriggerControlMode, FastBinaryDispatch, FastCommand};
use std::time::Duration;

pub use color_tables::COLOR_TABLES;
pub(crate) use color_tables::ColorTables;
pub use context_hardware::*;
pub use driver_triggers::DriverTrigger;
pub use events::*;
pub use machine::*;
pub use machine_system::*;
pub use power_filter_reading::*;

#[derive(Debug)]
pub enum MachinePort {
  Io,
  Exp,
}

pub enum MachineMessage {
  WatchdogPing,
  WatchdogClear,
  RefreshSwitchState,
  /// Configure a driver (DL). How it was triggered is cleared, so it's activated again to make it live.
  ConfigureDriver {
    driver_id: usize,
    config: DriverConfig,
  },
  /// Re-send a driver's configuration with new values, e.g. after an operator config change. Unlike `ConfigureDriver`
  /// the driver keeps how it was triggered: a live flipper stays live.
  UpdateDriverConfig {
    driver_id: usize,
    config: DriverConfig,
  },
  /// Trigger a driver (TL)
  TriggerDriver {
    driver_id: usize,
    mode: DriverTriggerControlMode,
    switch: Option<usize>,
  },
  /// Read the power filter board on a breakout of an expansion board, through a passthrough (EA, EB, IV, IF), and
  /// emit [`PowerFilterRead`] with what it reported
  ReadPowerFilter {
    address: fast_protocol::ExpAddress,
  },
  Dispatch {
    port: MachinePort,
    command: Box<dyn FastBinaryDispatch>,
  },
  Command {
    port: MachinePort,
    command: Box<dyn FastCommand>,
    timeout: Duration,
  },
}
