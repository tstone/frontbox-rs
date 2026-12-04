use std::collections::BTreeSet;

use fast_protocol::PowerOutput;

use crate::app::app_tracer::PowerFilterReadRequested;
use crate::machine::{PowerFilterRead, PowerFilterReading};
use crate::prelude::*;
use crate::provided::{FuseBlown, FusesRestored, PowerFilterStatus, PowerFilters, VoltageDropping};

/// Reads each FAST Smart Power Filter Board (FP-PWR-0007) wired in the hardware definition every 10 seconds, and
/// publishes what they reported as [`PowerFilters`]: the voltage of each output, and whether each has voltage. It
/// emits [`FuseBlown`] when an output loses its voltage, and [`FusesRestored`] once every output has it again, which
/// `WarningSystem` shows.
///
/// An output without voltage is read again every second, and only counts once it has had none for 3 reads in a row,
/// so a dip (coils firing, or the high voltage coming back up after the coin door closes) isn't a blown fuse. It then
/// runs the [`VoltageDropping`] routine, which a participant that knows the voltage is meant to be off halts, such as
/// `CoinDoorSystem` while the door is open. The fuse is reported if nothing halts it.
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
  /// Reads again soon, to confirm an output without voltage
  confirm_timer: Option<u64>,
  /// A `VoltageDropping` routine it started hasn't completed
  routine_running: bool,
  boards: Vec<Board>,
}

impl PowerFilterSystem {
  const PERIOD: Duration = Duration::from_secs(10);
  /// After this many reads in a row without an answer, a board isn't read again until the machine reconnects or the
  /// console asks for a read, as each one holds up the lights while it waits
  const MISSED_LIMIT: u32 = 3;
  /// Reads in a row an output has no voltage before it counts
  const CONFIRM_READS: u8 = 3;
  /// Time between the reads confirming an output has no voltage
  const CONFIRM_PERIOD: Duration = Duration::from_secs(1);

  pub fn new() -> Self {
    Self {
      timer: None,
      confirm_timer: None,
      routine_running: false,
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
    let any_reported_before = self.any_reported();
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

        for output in PowerOutput::ALL {
          let dead_reads = &mut board.dead_reads[output.index()];
          if reading.is_fuse_intact(output) {
            *dead_reads = 0;
            if board.reported.remove(&output) {
              log::info!(
                target: "frontbox::power_filter",
                "🔋 The {} output of the power filter board at {address} has voltage again",
                output.label()
              );
            }
          } else if !board.reported.contains(&output) {
            *dead_reads = dead_reads.saturating_add(1);
          }
        }
        board.reading = Some(reading);

        let confirmed = board.confirmed();
        if !confirmed.is_empty() && !self.routine_running {
          self.routine_running = true;
          ctx
            .routines
            .new(VoltageDropping {
              address,
              outputs: confirmed,
            })
            .start();
        }
      }
    }

    if self.confirm_timer.is_none() && self.boards.iter().any(Board::is_confirming) {
      self.confirm_timer = Some(ctx.timers.start(ConfirmRead, Self::CONFIRM_PERIOD.once()));
    }
    if any_reported_before && !self.any_reported() {
      ctx.emit(FusesRestored);
    }
    self.publish(ctx);
  }

  /// Nothing said the outputs were meant to be without voltage, so their fuses are reported, or something did, so
  /// they're counted again from the next read
  fn on_routine_completed(
    &mut self,
    done: &RoutineCompleted<VoltageDropping>,
    ctx: &SystemContext,
  ) {
    self.routine_running = false;
    let address = done.routine.address;
    let Some(board) = self.boards.iter_mut().find(|b| b.address == address) else {
      return;
    };
    for &output in &done.routine.outputs {
      let still_dead = board
        .reading
        .is_some_and(|reading| !reading.is_fuse_intact(output));
      if !still_dead {
        continue;
      }
      board.dead_reads[output.index()] = 0;
      if done.completion != RoutineCompletion::AllSteps {
        log::debug!(
          target: "frontbox::power_filter",
          "🔋 The {} output of the power filter board at {address} has no voltage, as it's meant to",
          output.label()
        );
      } else if board.reported.insert(output) {
        log::warn!(
          target: "frontbox::power_filter",
          "🔋 The {} output of the power filter board at {address} has no voltage, its fuse may be blown",
          output.label()
        );
        ctx.emit(FuseBlown { address, output });
      }
    }
  }

  /// Some fuse was reported blown and hasn't had its voltage back since
  fn any_reported(&self) -> bool {
    self.boards.iter().any(|board| !board.reported.is_empty())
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
        dead_reads: [0; PowerOutput::ALL.len()],
        reported: BTreeSet::new(),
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
    } else if event.is::<ConfirmRead>() {
      self.confirm_timer = None;
      self.read(ctx);
    } else if let Some(done) = event.downcast_ref::<RoutineCompleted<VoltageDropping>>() {
      self.on_routine_completed(done, ctx);
    } else if let Some(read) = event.downcast_ref::<PowerFilterRead>() {
      self.on_read(read.address, read.reading, ctx);
    } else if event.is::<MachineReconnected>() || event.is::<PowerFilterReadRequested>() {
      self.read_all(ctx);
    }
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.timer.take());
    ctx.timers.cancel(self.confirm_timer.take());
  }
}

/// A power filter board from the hardware definition, and what it last reported
struct Board {
  address: ExpAddress,
  reading: Option<PowerFilterReading>,
  /// Reads in a row it didn't answer
  missed: u32,
  /// Reads in a row each output has had no voltage, by [`PowerOutput::index`]. Not counted once it's reported.
  dead_reads: [u8; PowerOutput::ALL.len()],
  /// Outputs reported with `FuseBlown`, until they have voltage again
  reported: BTreeSet<PowerOutput>,
}

impl Board {
  /// Outputs without voltage for enough reads to count, and not yet reported
  fn confirmed(&self) -> Vec<PowerOutput> {
    PowerOutput::ALL
      .into_iter()
      .filter(|output| self.dead_reads[output.index()] >= PowerFilterSystem::CONFIRM_READS)
      .collect()
  }

  /// An output has had no voltage, but not for enough reads to count yet
  fn is_confirming(&self) -> bool {
    self
      .dead_reads
      .iter()
      .any(|&reads| reads > 0 && reads < PowerFilterSystem::CONFIRM_READS)
  }
}

#[derive(serde::Serialize, Event)]
struct ReadPowerFilters;

#[derive(serde::Serialize, Event)]
struct ConfirmRead;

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

  /// Up to the read that finds an output without voltage, and the reads confirming it
  const READ_AND_CONFIRM: Duration = Duration::from_secs(13);

  #[test]
  fn reports_a_fuse_blown_and_restored() {
    let mut s = Scenario::new(app()).start();
    let blown = s.record(|e: &FuseBlown| (e.address, e.output));
    let restored = s.record(|_: &FusesRestored| ());

    s.blow_fuse(PowerOutput::Playfield);
    s.advance(READ_AND_CONFIRM);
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
    s.advance(READ_AND_CONFIRM);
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
    // read now, and then confirmed
    s.advance(Duration::from_secs(3));
    assert_eq!(blown.take(), [PowerOutput::Cpu]);
  }

  #[test]
  fn a_dip_that_comes_back_before_its_confirmed_isnt_reported() {
    let mut s = Scenario::new(app()).start();
    let blown = s.record(|e: &FuseBlown| e.output);

    s.blow_fuse(PowerOutput::HighVoltage1);
    s.advance(Duration::from_secs(10));
    s.replace_fuse(PowerOutput::HighVoltage1);
    s.advance(Duration::from_secs(20));
    assert!(blown.take().is_empty());
  }

  #[test]
  fn nothing_is_reported_while_a_participant_says_the_voltage_is_meant_to_be_off() {
    let mut app = app();
    app
      .system(Interlock { cut: true })
      .routine::<VoltageDropping>(routine![Interlock]);
    let mut s = Scenario::new(app).start();
    let blown = s.record(|e: &FuseBlown| e.output);

    s.blow_fuse(PowerOutput::HighVoltage1);
    s.advance(Duration::from_secs(60));
    assert!(blown.take().is_empty());

    // the interlock closes, and there's still no voltage
    s.act(|ctx| {
      ctx
        .systems
        .with::<Interlock, _>(|interlock| interlock.cut = false)
    });
    s.advance(READ_AND_CONFIRM);
    assert_eq!(blown.take(), [PowerOutput::HighVoltage1]);
  }

  /// Cuts the high voltage while `cut`, as a coin door interlock does while the door is open
  struct Interlock {
    cut: bool,
  }

  impl System for Interlock {
    fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
      if routine.is::<VoltageDropping>() {
        match self.cut {
          true => ctx.routines.halt::<VoltageDropping>(),
          false => ctx.routines.complete_step::<VoltageDropping>(),
        }
      }
    }
  }
}
