use crate::app::app_tracer::PowerFilterReadRequested;
use crate::machine::{PowerFilterRead, PowerFilterReading};
use crate::prelude::*;
use crate::provided::{FuseBlown, FusesRestored, PowerFilterStatus, PowerFilters};

/// Reads each FAST Smart Power Filter Board (FP-PWR-0007) wired in the hardware definition every 10 seconds, and
/// publishes what they reported as [`PowerFilters`]: the voltage of each output, and whether each has voltage. It
/// emits [`FuseBlown`] when an output loses its voltage, and [`FusesRestored`] once every output has it again, which
/// `WarningSystem` shows.
///
/// The framework starts it. It reads the boards wired with [`ExpBoard::wire_power_filter`], and does nothing if there
/// are none. The Neuron only finds a board on its breakouts when it powers up, so power the machine off to move one.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// let exp_network = ExpNetwork::new(vec![ExpBoard::neuron("FP-CPU-2000-6").wire_power_filter(1)]);
/// ```
pub struct PowerFilterSystem {
  timer: Option<u64>,
  boards: Vec<Board>,
}

impl PowerFilterSystem {
  const PERIOD: Duration = Duration::from_secs(10);
  /// After this many reads in a row without an answer, a board isn't read again until the machine reconnects or the
  /// console asks for a read, as each one holds up the lights while it waits
  const MISSED_LIMIT: u32 = 3;

  pub fn new() -> Self {
    Self {
      timer: None,
      boards: Vec::new(),
    }
  }

  /// Read every board, including any that stopped answering
  fn read_all(&mut self, ctx: &SystemContext) {
    for board in &mut self.boards {
      board.missed = 0;
    }
    self.read(ctx);
  }

  /// Read the boards that are still answering
  fn read(&self, ctx: &SystemContext) {
    let machine = ctx.systems.expect::<MachineSystem>();
    for board in &self.boards {
      if board.missed < Self::MISSED_LIMIT {
        machine.read_power_filter(board.address);
      }
    }
  }

  fn on_read(
    &mut self,
    address: ExpAddress,
    reading: Option<PowerFilterReading>,
    ctx: &SystemContext,
  ) {
    let any_blown_before = self.any_blown();
    let Some(board) = self.boards.iter_mut().find(|b| b.address == address) else {
      return;
    };

    match reading {
      None => {
        board.missed += 1;
        if board.missed >= Self::MISSED_LIMIT {
          log::error!(
            target: "frontbox::power_filter",
            "🔋 The power filter board at {address} didn't answer {} reads in a row, no longer reading it until the machine reconnects",
            board.missed
          );
        } else {
          log::warn!(target: "frontbox::power_filter", "🔋 The power filter board at {address} didn't answer");
        }
      }
      Some(reading) => {
        if board.reading.is_none() {
          log::info!(target: "frontbox::power_filter", "🔋 Reading the power filter board at {address}");
        }
        log::trace!(target: "frontbox::power_filter", "🔋 {address}: {reading:?}");
        board.missed = 0;

        let before = board.reading.map(|r| r.fuses).unwrap_or_default();
        for output in reading.blown_fuses() {
          if before.is_intact(output) {
            log::warn!(
              target: "frontbox::power_filter",
              "🔋 The {} output of the power filter board at {address} has no voltage, its fuse may be blown",
              output.label()
            );
            ctx.emit(FuseBlown { address, output });
          }
        }
        for output in before.blown() {
          if reading.is_fuse_intact(output) {
            log::info!(
              target: "frontbox::power_filter",
              "🔋 The {} output of the power filter board at {address} has voltage again",
              output.label()
            );
          }
        }
        board.reading = Some(reading);
      }
    }

    if any_blown_before && !self.any_blown() {
      ctx.emit(FusesRestored);
    }
    self.publish(ctx);
  }

  fn any_blown(&self) -> bool {
    self
      .boards
      .iter()
      .filter_map(|board| board.reading)
      .any(|reading| reading.blown_fuses().next().is_some())
  }

  fn publish(&self, ctx: &SystemContext) {
    ctx.states.set(PowerFilters {
      boards: self
        .boards
        .iter()
        .map(|board| PowerFilterStatus {
          address: board.address,
          reading: board.reading,
          answering: board.missed == 0,
        })
        .collect(),
    });
  }
}

impl Default for PowerFilterSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for PowerFilterSystem {
  fn requires(requires: &mut Requires<Self>) {
    requires.system::<MachineSystem>();
  }

  fn description() -> Option<&'static str> {
    Some("Reads the power filter boards' voltages and fuses, and reports a blown fuse")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.boards = ctx
      .exp_network
      .iter()
      .filter_map(|board| board.power_filter_address())
      .map(|address| Board {
        address,
        reading: None,
        missed: 0,
      })
      .collect();
    if self.boards.is_empty() {
      return;
    }

    self.publish(ctx);
    self.timer = Some(
      ctx
        .timers
        .start(ReadPowerFilters, Timer::Forever(Self::PERIOD)),
    );
    self.read(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<ReadPowerFilters>() {
      self.read(ctx);
    } else if let Some(read) = event.downcast_ref::<PowerFilterRead>() {
      self.on_read(read.address, read.reading, ctx);
    } else if event.is::<MachineReconnected>() || event.is::<PowerFilterReadRequested>() {
      self.read_all(ctx);
    }
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.timer.take());
  }
}

/// A power filter board from the hardware definition, and what it last reported
struct Board {
  address: ExpAddress,
  reading: Option<PowerFilterReading>,
  /// Reads in a row it didn't answer
  missed: u32,
}

#[derive(serde::Serialize, Event)]
struct ReadPowerFilters;

#[cfg(test)]
mod tests {
  use fast_protocol::PowerOutput;

  use super::*;
  use crate::testing::Scenario;

  const NEURON_BREAKOUT_1: ExpAddress = ExpAddress {
    board_address: 0x48,
    breakout: Some(1),
  };

  fn app() -> App {
    App::new(BootConfig {
      config_path: None,
      exp_network: ExpNetwork::new(vec![ExpBoard::neuron("FP-CPU-2000-6").wire_power_filter(1)]),
      ..Default::default()
    })
  }

  fn status(s: &mut Scenario) -> PowerFilterStatus {
    let filters = s.act(|ctx| ctx.states.get::<PowerFilters>());
    assert_eq!(filters.boards.len(), 1);
    filters.boards[0].clone()
  }

  #[test]
  fn reads_the_board_in_the_hardware_definition() {
    let mut s = Scenario::new(app()).start();
    let status = status(&mut s);
    assert_eq!(status.address, NEURON_BREAKOUT_1);
    assert!(status.answering);
    let reading = status.reading.expect("the board was read");
    assert_eq!(reading.volts(PowerOutput::HighVoltage1), 48.0);
    assert_eq!(reading.blown_fuses().count(), 0);
  }

  #[test]
  fn lists_no_boards_without_one() {
    let mut s = Scenario::new(App::new(BootConfig {
      config_path: None,
      ..Default::default()
    }))
    .start();
    assert!(
      s.act(|ctx| ctx.states.get::<PowerFilters>())
        .boards
        .is_empty()
    );
  }

  #[test]
  fn reports_a_fuse_blown_and_restored() {
    let mut s = Scenario::new(app()).start();
    let blown = s.record(|e: &FuseBlown| (e.address, e.output));
    let restored = s.record(|_: &FusesRestored| ());

    s.blow_fuse(PowerOutput::Playfield);
    s.advance(Duration::from_secs(10));
    assert_eq!(blown.take(), [(NEURON_BREAKOUT_1, PowerOutput::Playfield)]);
    let reading = status(&mut s).reading.unwrap();
    assert!(!reading.is_fuse_intact(PowerOutput::Playfield));
    assert_eq!(reading.volts(PowerOutput::Playfield), 0.0);

    // still blown, so not reported again
    s.advance(Duration::from_secs(10));
    assert!(blown.take().is_empty());

    s.replace_fuse(PowerOutput::Playfield);
    s.advance(Duration::from_secs(10));
    assert_eq!(restored.take().len(), 1);
  }

  #[test]
  fn restored_only_once_every_fuse_is() {
    let mut s = Scenario::new(app()).start();
    let restored = s.record(|_: &FusesRestored| ());

    s.blow_fuse(PowerOutput::Cabinet);
    s.blow_fuse(PowerOutput::Backbox);
    s.advance(Duration::from_secs(10));
    s.replace_fuse(PowerOutput::Cabinet);
    s.advance(Duration::from_secs(10));
    assert!(restored.take().is_empty());

    s.replace_fuse(PowerOutput::Backbox);
    s.advance(Duration::from_secs(10));
    assert_eq!(restored.take().len(), 1);
  }

  #[test]
  fn reads_now_when_the_console_asks() {
    let mut s = Scenario::new(app()).start();
    let blown = s.record(|e: &FuseBlown| e.output);

    s.blow_fuse(PowerOutput::Cpu);
    s.emit(PowerFilterReadRequested);
    assert_eq!(blown.take(), [PowerOutput::Cpu]);
  }
}
