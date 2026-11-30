use crate::machine::{PowerFilterRead, PowerFilterReading};
use crate::prelude::*;
use crate::provided::{FuseBlown, FusesRestored};

/// Reads a FAST Smart Power Filter Board (FP-PWR-0007) every 10 seconds, keeping what it last reported: the
/// voltage of each of its six outputs, and whether each has voltage. It emits [`FuseBlown`] when an output loses its
/// voltage, and [`FusesRestored`] once every output has it again, which `WarningSystem` shows.
///
/// The board connects to one of the Neuron's breakouts (the "Neuron Monitoring" connector, with a straight-through
/// cable). The Neuron only finds a board on its breakouts when it powers up, so power the machine off to move it.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # use frontbox_core::provided::PowerFilterSystem;
/// # let mut app = App::new(BootConfig { config_path: None, ..Default::default() });
/// app.system(PowerFilterSystem::new(1));
/// ```
pub struct PowerFilterSystem {
  handle: SystemHandle,
  address: ExpAddress,
  period: Duration,
  timer: Option<u64>,
  reading: Option<PowerFilterReading>,
  /// Reads in a row the board didn't answer
  missed: u32,
}

impl PowerFilterSystem {
  /// After this many reads in a row without an answer, it stops reading until the machine reconnects, as each one
  /// holds up the lights while it waits
  const MISSED_LIMIT: u32 = 3;

  /// A board on one of the Neuron's breakouts, numbered as on the PCB
  pub fn new(breakout: u8) -> Self {
    Self {
      handle: SystemHandle::default(),
      address: ExpAddress::new(0x48, Some(breakout)),
      period: Duration::from_secs(10),
      timer: None,
      reading: None,
      missed: 0,
    }
  }

  /// How often the board is read, 10 seconds unless this says otherwise. Each read holds up the lights for a moment.
  pub fn period(mut self, period: Duration) -> Self {
    self.period = period;
    self
  }

  /// What the board last reported. None until it first answers, or once it's stopped answering.
  pub fn reading(&self) -> Option<&PowerFilterReading> {
    self.reading.as_ref()
  }

  fn start_reading(&mut self, ctx: &SystemContext) {
    self.missed = 0;
    if self.timer.is_none() {
      self.timer = Some(
        ctx
          .timers
          .start(ReadPowerFilter, Timer::Forever(self.period)),
      );
    }
    self.read(ctx);
  }

  fn read(&self, ctx: &SystemContext) {
    ctx
      .systems
      .expect::<MachineSystem>()
      .read_power_filter(self.address);
  }

  fn on_read(&mut self, reading: Option<PowerFilterReading>, ctx: &SystemContext) {
    let Some(reading) = reading else {
      self.missed += 1;
      if self.missed >= Self::MISSED_LIMIT {
        log::error!(
          target: "frontbox::power_filter",
          "🔋 The power filter board at {} didn't answer {} reads in a row, no longer reading it until the machine reconnects",
          self.address,
          self.missed
        );
        ctx.timers.cancel(self.timer.take());
        self.reading = None;
      } else {
        log::warn!(target: "frontbox::power_filter", "🔋 The power filter board at {} didn't answer", self.address);
      }
      return;
    };
    self.missed = 0;

    let before = self.reading.map(|r| r.fuses).unwrap_or_default();
    if self.reading.is_none() {
      log::info!(target: "frontbox::power_filter", "🔋 Reading the power filter board at {}", self.address);
    }
    log::trace!(target: "frontbox::power_filter", "🔋 {:?}", reading);

    for output in reading.blown_fuses() {
      if before.is_intact(output) {
        log::warn!(
          target: "frontbox::power_filter",
          "🔋 The {} output has no voltage, its fuse may be blown",
          output.label()
        );
        ctx.emit(FuseBlown { output });
      }
    }
    for output in before.blown() {
      if reading.is_fuse_intact(output) {
        log::info!(target: "frontbox::power_filter", "🔋 The {} output has voltage again", output.label());
      }
    }
    if before.blown().next().is_some() && reading.blown_fuses().next().is_none() {
      ctx.emit(FusesRestored);
    }

    self.reading = Some(reading);
  }
}

impl System for PowerFilterSystem {
  fn description() -> Option<&'static str> {
    Some("Reads the power filter board's voltages and fuses, and reports a blown fuse")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
    self.start_reading(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<ReadPowerFilter>() {
      self.read(ctx);
    } else if let Some(read) = event.downcast_ref::<PowerFilterRead>()
      && read.address == self.address
    {
      self.on_read(read.reading, ctx);
    } else if event.is::<MachineReconnected>() {
      self.start_reading(ctx);
    }
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.timer.take());
  }
}

#[derive(serde::Serialize, Event)]
struct ReadPowerFilter;

#[cfg(test)]
mod tests {
  use fast_protocol::PowerOutput;

  use super::*;
  use crate::testing::Scenario;

  fn app() -> App {
    let mut app = App::new(BootConfig {
      config_path: None,
      ..Default::default()
    });
    app.system(PowerFilterSystem::new(1));
    app
  }

  fn reading(s: &mut Scenario) -> Option<PowerFilterReading> {
    s.act(|ctx| {
      ctx
        .systems
        .with::<PowerFilterSystem, _>(|system| system.reading().copied())
    })
    .flatten()
  }

  #[test]
  fn reads_the_board() {
    let mut s = Scenario::new(app()).start();
    let reading = reading(&mut s).expect("the board was read");
    assert_eq!(reading.volts(PowerOutput::HighVoltage1), 48.0);
    assert_eq!(reading.blown_fuses().count(), 0);
  }

  #[test]
  fn reports_a_fuse_blown_and_restored() {
    let mut s = Scenario::new(app()).start();
    let blown = s.record(|e: &FuseBlown| e.output);
    let restored = s.record(|_: &FusesRestored| ());

    s.blow_fuse(PowerOutput::Playfield);
    s.advance(Duration::from_secs(10));
    assert_eq!(blown.take(), [PowerOutput::Playfield]);
    let reading = reading(&mut s).unwrap();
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
}
