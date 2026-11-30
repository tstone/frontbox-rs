use std::collections::HashMap;
use std::time::Duration;

use crate::hardware::*;
use crate::machine::driver_triggers::{DriverTrigger, DriverTriggers};
use crate::machine::machine_metrics::{BOOTS, MINUTES_ON};
use crate::machine::*;
use crate::operator_config::ConfigChanged;
use crate::prelude::app_message::AppMessage;
use crate::prelude::app_tracer::{DriverState, TraceEvent};
use crate::prelude::*;
use fast_protocol::*;
use tokio::sync::mpsc;

pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_millis(100);

const MINUTE: Duration = Duration::from_secs(60);

/// Primary interface for interaction with FAST hardware
pub struct MachineSystem {
  machine_sender: mpsc::UnboundedSender<MachineMessage>,
  app_sender: mpsc::UnboundedSender<AppMessage>,
  /// The mode last sent to each driver. This is the only thing that sends DL at runtime, so unlike `ctx.drivers`,
  /// which catches up a pass later, it's never behind the board.
  driver_modes: HashMap<usize, DriverMode>,
  /// How each driver was last left live, to count the fires the hardware makes on its own
  triggers: DriverTriggers,
  /// What's in the boards' color tables. The boards lose them when they reset, so they're sent again on reconnect.
  color_tables: ColorTables,
  /// Running time not yet counted toward `MINUTES_ON`
  uncounted: Duration,
  /// TEMPORARY: what the color table saves on the EXP bus, logged every `ColorTableStats::EVERY`
  color_table_stats: ColorTableStats,
  /// Cleared once the machine reports it lost its connection to the hardware
  connected: bool,
}

#[allow(unused)]
impl MachineSystem {
  pub(crate) fn new(
    machine_sender: mpsc::UnboundedSender<MachineMessage>,
    app_sender: mpsc::UnboundedSender<AppMessage>,
  ) -> Self {
    Self {
      machine_sender,
      app_sender,
      driver_modes: HashMap::new(),
      triggers: DriverTriggers::default(),
      color_tables: ColorTables::default(),
      uncounted: Duration::ZERO,
      color_table_stats: ColorTableStats::default(),
      connected: true,
    }
  }

  /// Whether the machine is connected to the hardware. See [`MachineDisconnected`].
  pub fn is_connected(&self) -> bool {
    self.connected
  }

  /// Ping the watchdog to prevent it from triggering a reset (WD)
  pub fn ping_watchdog(&self) {
    self.machine_sender.send(MachineMessage::WatchdogPing).ok();
  }

  /// Immediately expire the watchdog (WD:0)
  pub fn clear_watchdog(&self) {
    self.machine_sender.send(MachineMessage::WatchdogClear).ok();
  }

  pub fn reset_expansion_network(&self, ctx: &ServiceContext) {
    for board in ctx.exp_network.iter() {
      self
        .machine_sender
        .send(MachineMessage::Command {
          port: MachinePort::Exp,
          command: Box::new(BoardResetCommand::new(board.address)),
          timeout: COMMAND_TIMEOUT,
        })
        .ok();
    }
  }

  /// Configure a driver with a specific mode (e.g. enable with certain power level, or set to automatic) (DL)
  ///
  /// The driver has to be activated again to make it live. `ctx.drivers` shows the new mode from the next pass, and
  /// operator config changes are re-sent with it.
  pub fn configure_driver(&mut self, driver: &str, mode: DriverMode, ctx: &ServiceContext) {
    if let Some(driver) = ctx.drivers.get(driver) {
      self
        .machine_sender
        .send(MachineMessage::ConfigureDriver {
          driver_id: driver.id,
          config: mode.to_config(&ctx),
        })
        .ok();
      self.driver_modes.insert(driver.id, mode.clone());
      // a DL disconnects the driver's switch until it's activated again
      self.triggers.cleared(driver.id);
      self
        .app_sender
        .send(AppMessage::DriverModeChange(driver.id, mode))
        .ok();
    }
  }

  /// Activate a driver based on an activation mode (e.g. tap, automatic, or virtual switch) (TL)
  pub fn activate_driver(&mut self, driver: &str, mode: ActivationMode, ctx: &ServiceContext) {
    if let Some(driver) = ctx.drivers.get(driver) {
      let (control_mode, switch) = match mode {
        ActivationMode::Automatic => (
          DriverTriggerControlMode::Automatic,
          self.trigger_switch(driver.id, ctx),
        ),
        ActivationMode::Tap => (DriverTriggerControlMode::Manual, None),
        ActivationMode::VirtualSwitchOn => (DriverTriggerControlMode::On, None),
      };
      self.trigger_driver(driver.id, control_mode, switch, ctx);
    }
  }

  /// Whether the driver's current mode is triggered by a physical switch automatically or not
  pub fn is_switch_triggered(&self, driver: &str, ctx: &ServiceContext) -> bool {
    ctx
      .drivers
      .get(driver)
      .and_then(|driver| self.driver_modes.get(&driver.id))
      .is_some_and(|mode| mode.trigger_switch().is_some())
  }

  /// The switch that triggers the driver in its current mode
  fn trigger_switch(&self, driver_id: usize, ctx: &ServiceContext) -> Option<usize> {
    let name = self.driver_modes.get(&driver_id)?.trigger_switch()?;
    let switch = ctx.switches.by_name(name).map(|sw| sw.id);
    if switch.is_none() {
      log::error!(
        target: "frontbox::machine",
        "Driver {:X} is triggered by unknown switch \"{}\"",
        driver_id,
        name
      );
    }
    switch
  }

  /// Deactivate a driver based on a deactivation mode (e.g. automatic, or virtual switch) (TL)
  pub fn deactivate_driver(&mut self, driver: &str, mode: DeactivationMode, ctx: &ServiceContext) {
    if let Some(driver) = ctx.drivers.get(driver) {
      let control_mode: DriverTriggerControlMode = match mode {
        DeactivationMode::Disabled => DriverTriggerControlMode::Off,
        DeactivationMode::VirtualSwitchOff => DriverTriggerControlMode::Off,
      };
      self.trigger_driver(driver.id, control_mode, None, ctx);
    }
  }

  fn trigger_driver(
    &mut self,
    driver: usize,
    mode: DriverTriggerControlMode,
    switch: Option<usize>,
    ctx: &ServiceContext,
  ) {
    self.triggers.triggered(driver, mode, switch);
    if matches!(mode, DriverTriggerControlMode::Manual)
      && let Some(counters) = ctx.drivers.fire_counters(driver)
    {
      ctx.metrics.inc(&counters.tapped);
    }

    let driver_state = match &mode {
      DriverTriggerControlMode::On => Some(DriverState::On),
      DriverTriggerControlMode::Off => Some(DriverState::Off),
      DriverTriggerControlMode::Manual => Some(DriverState::Fired),
      _ => None,
    };

    self
      .machine_sender
      .send(MachineMessage::TriggerDriver {
        driver_id: driver,
        mode,
        switch,
      })
      .ok();

    // a tap leaves the driver under manual control, so one its switch fires (a pop, a sling) would go dead until it's
    // made automatic again
    if matches!(mode, DriverTriggerControlMode::Manual)
      && let DriverTrigger::Automatic { switch } = self.triggers.current_trigger(driver)
    {
      self
        .machine_sender
        .send(MachineMessage::TriggerDriver {
          driver_id: driver,
          mode: DriverTriggerControlMode::Automatic,
          switch,
        })
        .ok();
    }

    if let Some(state) = driver_state {
      self
        .app_sender
        .send(AppMessage::TracerEvent(TraceEvent::DriverStateChange {
          driver_id: driver,
          state,
        }))
        .ok();
    }
  }

  /// FAST never reports fires it makes from hardware rules (flippers, slings, pops), so they're counted from the
  /// switch change that caused them, for each driver left automatic on that switch whose mode fires on this state.
  fn count_switch_fires(&self, switch_id: usize, state: SwitchState, ctx: &SystemContext) {
    for driver_id in self.triggers.automatic_on(switch_id) {
      let fires = self
        .driver_modes
        .get(&driver_id)
        .and_then(DriverMode::fires_on)
        .is_some_and(|(_, fires_on)| fires_on == state);
      if fires && let Some(counters) = ctx.drivers.fire_counters(driver_id) {
        ctx.metrics.inc(&counters.switched);
      }
    }
  }

  /// Send every driver its mode and trigger again (primarily for after the machine reconnects)
  fn restore_drivers(&self, ctx: &SystemContext) {
    for (driver_id, mode) in &self.driver_modes {
      self
        .machine_sender
        .send(MachineMessage::ConfigureDriver {
          driver_id: *driver_id,
          config: mode.to_config(ctx),
        })
        .ok();
    }
    for (driver_id, mode, switch) in self.triggers.live() {
      self
        .machine_sender
        .send(MachineMessage::TriggerDriver {
          driver_id,
          mode,
          switch,
        })
        .ok();
    }
  }

  /// Find the config by key, and update any drivers that use it
  fn update_drivers_on_config_change(&self, key: &'static str, ctx: &SystemContext) {
    for (driver_id, mode) in &self.driver_modes {
      if mode.configs().iter().any(|config| config.key == key) {
        self
          .machine_sender
          .send(MachineMessage::UpdateDriverConfig {
            driver_id: *driver_id,
            config: mode.to_config(ctx),
          })
          .ok();
      }
    }
  }

  /// Request the current state of all switches (SA). This will also automatically update Context with the latest switch states.
  pub fn refresh_switch_state(&self) {
    self
      .machine_sender
      .send(MachineMessage::RefreshSwitchState)
      .ok();
  }

  /// Configure a switch to report in a certain way (e.g. inverted, or with debounce) (SL)
  pub fn configure_switch(
    &self,
    switch: &str,
    inverted: bool,
    debounce_close: Option<Duration>,
    debounce_open: Option<Duration>,
    ctx: &ServiceContext,
  ) {
    if let Some(switch) = ctx.switches.get(switch) {
      let reporting = if inverted {
        SwitchReportingMode::ReportInverted
      } else {
        SwitchReportingMode::ReportNormal
      };
      self
        .machine_sender
        .send(MachineMessage::Command {
          port: MachinePort::Io,
          command: Box::new(ConfigureSwitchCommand::new(
            switch.id,
            reporting,
            debounce_close,
            debounce_open,
          )),
          timeout: COMMAND_TIMEOUT,
        })
        .ok();
    }
  }

  /// Set the color of each LED, already in its channel order. LEDs whose color is in their board's color table are set
  /// to its entry in one command (RC), and the rest by color in another (RD).
  pub(crate) fn set_leds(&mut self, address: ExpAddress, led_states: Vec<(u8, Rgb)>) {
    if cfg!(debug_assertions) {
      self
        .app_sender
        .send(AppMessage::TracerEvent(TraceEvent::LedsRGBChange {
          expansion: address.board_address,
          breakout: address.breakout,
          states: led_states.clone(),
        }))
        .ok();
    }

    // TEMPORARY: measuring the color table, see `ColorTableStats`
    self.color_table_stats.without_table_bytes +=
      SetLedsBinaryCommand::new(address, led_states.clone())
        .to_bytes()
        .len();

    let mut from_table = Vec::new();
    let mut by_color = Vec::new();
    for (index, color) in led_states {
      match self.color_tables.entry(address, color) {
        Some(entry) => from_table.push((index, entry)),
        None => by_color.push((index, color)),
      }
    }
    if !from_table.is_empty() {
      let command = SetLedsFromTableBinaryCommand::new(address, from_table.clone());
      self.color_table_stats.by_entry += from_table.len();
      self.color_table_stats.sent_bytes += command.to_bytes().len();
      self.dispatch_exp(command);
    }
    if !by_color.is_empty() {
      let command = SetLedsBinaryCommand::new(address, by_color.clone());
      self.color_table_stats.by_color += by_color.len();
      self.color_table_stats.sent_bytes += command.to_bytes().len();
      self.dispatch_exp(command);
    }
  }

  /// Set multiple LEDs on a port/breakout to the same color (RB), already in their channel order
  pub(crate) fn set_multiple_leds(&self, address: ExpAddress, color: Rgb, indexes: Vec<u8>) {
    if cfg!(debug_assertions) {
      self
        .app_sender
        .send(AppMessage::TracerEvent(TraceEvent::LedsRGBChange {
          expansion: address.board_address,
          breakout: address.breakout,
          states: indexes
            .clone()
            .into_iter()
            .map(|index| (index, color))
            .collect(),
        }))
        .ok();
    }

    self
      .machine_sender
      .send(MachineMessage::Dispatch {
        port: MachinePort::Exp,
        command: Box::new(SetMultipleLedsBinaryCommand::new(address, color, indexes)),
      })
      .ok();
  }

  /// Set all LEDs on a port/breakout to the same color (RA), already in their channel order
  pub(crate) fn set_all_leds(&self, address: ExpAddress, color: Rgb) {
    // TODO: tracer support

    self
      .machine_sender
      .send(MachineMessage::Dispatch {
        port: MachinePort::Exp,
        command: Box::new(SetAllLedsCommand::new(address, color)),
      })
      .ok();
  }

  /// Fill the boards' color tables with `colors` (RT), in place of any before. From then on, an LED set to one of them
  /// is set by its entry. See [`ContextLights::use_color_table`].
  pub(crate) fn use_color_table(&mut self, colors: Vec<Rgb>, ctx: &ServiceContext) {
    let changed = self
      .color_tables
      .use_colors(colors, &ctx.lights, &ctx.config);
    self.send_color_table_entries(changed);
  }

  /// Send the color table entries again whose color a correction changed
  fn refresh_color_tables(&mut self, ctx: &SystemContext) {
    let changed = self.color_tables.refresh(&ctx.lights, &ctx.config);
    self.send_color_table_entries(changed);
  }

  fn send_color_table_entries(&self, entries: Vec<(u8, u8, Rgb)>) {
    for (board_address, entry, color) in entries {
      self.dispatch_exp(SetColorTableCommand::new(board_address, entry, color));
    }
  }

  fn dispatch_exp(&self, command: impl FastBinaryDispatch + 'static) {
    self
      .machine_sender
      .send(MachineMessage::Dispatch {
        port: MachinePort::Exp,
        command: Box::new(command),
      })
      .ok();
  }

  /// Set the white channel of multiple LEDs in a single command (RZ)
  pub(crate) fn set_leds_white(&self, address: ExpAddress, led_states: Vec<(u8, u8)>) {
    self
      .machine_sender
      .send(MachineMessage::Dispatch {
        port: MachinePort::Exp,
        command: Box::new(SetWhiteBinaryCommand::new(address, led_states)),
      })
      .ok();
  }

  /// Report switches that aren't in their initial state. Only done at boot: a reconnect isn't checked, as by then the
  /// switches are wherever play left them.
  fn check_initial_switch_states(&self, ctx: &SystemContext) {
    let switches: Vec<MisalignedSwitch> = ctx
      .switches
      .misaligned()
      .into_iter()
      .map(|(switch, expected)| MisalignedSwitch {
        switch: switch.clone(),
        expected,
      })
      .collect();
    if switches.is_empty() {
      return;
    }
    for misaligned in &switches {
      log::warn!(
        target: "frontbox::switches",
        "Switch '{}' should be {:?} at boot, but isn't",
        misaligned.switch.name,
        misaligned.expected
      );
    }
    ctx.emit(BootSwitchMisalignmentFound { switches });
  }
}

impl System for MachineSystem {
  fn description() -> Option<&'static str> {
    Some("Talks to the FAST hardware: passes switch changes in, and driver and light commands out")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.driver_modes = ctx
      .drivers
      .modes()
      .map(|(driver_id, mode)| (driver_id, mode.clone()))
      .collect();
    ctx.metrics.inc(&BOOTS);
    self.check_initial_switch_states(ctx);
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    self.uncounted += delta;
    if self.uncounted >= MINUTE {
      self.uncounted -= MINUTE;
      ctx.metrics.inc(&MINUTES_ON);
    }
    self.color_table_stats.tick(delta);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<MachineDisconnected>() {
      self.connected = false;
    } else if event.is::<MachineReconnected>() {
      self.connected = true;
      self.restore_drivers(ctx);
      self.send_color_table_entries(self.color_tables.entries());
    } else if let Some(ConfigChanged(key)) = event.downcast_ref::<ConfigChanged>() {
      self.update_drivers_on_config_change(key, ctx);
      if ctx
        .lights
        .corrections()
        .any(|correction| correction.uses_config(key))
      {
        self.refresh_color_tables(ctx);
      }
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      self.count_switch_fires(switch.id, SwitchState::Closed, ctx);
    } else if let Some(SwitchOpened { switch }) = event.downcast_ref::<SwitchOpened>() {
      self.count_switch_fires(switch.id, SwitchState::Open, ctx);
    }
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    // Clear out LEDs, servos, etc.
    self.reset_expansion_network(ctx.into());

    // Disable drivers
    for driver in ctx.drivers.values() {
      self
        .machine_sender
        .send(MachineMessage::ConfigureDriver {
          driver_id: driver.id,
          config: DriverConfig::Disabled,
        })
        .ok();
    }
  }
}

/// TEMPORARY, for measuring the color table on the machine; revert before merging. The LEDs `set_leds` sent by table
/// entry (RC) and by color (RD), and the bytes that took next to the bytes the same LEDs cost as RD alone.
#[derive(Default)]
struct ColorTableStats {
  by_entry: usize,
  by_color: usize,
  sent_bytes: usize,
  without_table_bytes: usize,
  elapsed: Duration,
}

impl ColorTableStats {
  /// How often it's logged
  const EVERY: Duration = Duration::from_secs(10);

  /// Count time passing, and log and start over every `EVERY` if any LEDs were sent
  fn tick(&mut self, delta: Duration) {
    self.elapsed += delta;
    if self.elapsed < Self::EVERY {
      return;
    }
    let leds = self.by_entry + self.by_color;
    if leds > 0 {
      let seconds = self.elapsed.as_secs_f64();
      log::info!(
        target: "frontbox::machine::color_table",
        "🎨 {leds} LEDs in {seconds:.1}s, {:.0}% by entry. {} bytes ({:.0}/s), {} without the table: {:.0}% saved",
        100.0 * self.by_entry as f64 / leds as f64,
        self.sent_bytes,
        self.sent_bytes as f64 / seconds,
        self.without_table_bytes,
        100.0 * (1.0 - self.sent_bytes as f64 / self.without_table_bytes as f64),
      );
    }
    *self = Self::default();
  }
}

#[cfg(test)]
mod tests {
  use std::sync::LazyLock;

  use super::*;

  const COIL: &str = "coil";
  const COIL_ID: usize = 0xA;

  static POWER: LazyLock<Config<Power>> =
    LazyLock::new(|| Config::new("Coil Power", "", Power::FULL, Ranges::full_power()));
  static COIL_DEF: LazyLock<DriverDefinition> = LazyLock::new(|| {
    DriverDefinition::new(COIL)
      .mode(pulse_using_power())
      .build()
  });
  static OTHER_DEF: LazyLock<DriverDefinition> = LazyLock::new(|| {
    DriverDefinition::new("other")
      .mode(DriverMode::pulse().build())
      .build()
  });

  fn pulse_using_power() -> DriverMode {
    DriverMode::pulse()
      .trigger_mode(DriverTriggerMode::Switch("sw"))
      .initial_pwm_power(HardwareValue::Config(POWER.clone()))
      .build()
  }

  struct Harness {
    ctx: TestContext,
    machine: MachineSystem,
    machine_rx: mpsc::UnboundedReceiver<MachineMessage>,
    app_rx: mpsc::UnboundedReceiver<AppMessage>,
  }

  impl Harness {
    fn new() -> Self {
      let mut ctx = TestContext::default();
      ctx.base.drivers = DriverLookup::new(
        vec![
          IoAddressed {
            definition: &*COIL_DEF,
            assignment: IoAddress::new(0, 0),
            id: COIL_ID,
          },
          IoAddressed {
            definition: &*OTHER_DEF,
            assignment: IoAddress::new(0, 1),
            id: 0xB,
          },
        ],
        &[IoBoard {
          description: "test",
          switch_count: 8,
          driver_count: 8,
          driver_voltage: DriverVoltage::High,
        }],
      );
      ctx.insert_switch(Switch {
        name: "sw",
        id: 0x12,
        ..Default::default()
      });
      ctx.insert_switch(Switch {
        name: "other_sw",
        id: 0x13,
        ..Default::default()
      });

      let (machine_tx, machine_rx) = mpsc::unbounded_channel();
      let (app_tx, app_rx) = mpsc::unbounded_channel();
      let mut machine = MachineSystem::new(machine_tx, app_tx);
      machine.on_spawn(&ctx.sys_ctx());

      Self {
        ctx,
        machine,
        machine_rx,
        app_rx,
      }
    }

    fn configure(&mut self, mode: DriverMode) {
      self
        .machine
        .configure_driver(COIL, mode, &self.ctx.svc_ctx());
    }

    fn activate(&mut self, mode: ActivationMode) {
      self
        .machine
        .activate_driver(COIL, mode, &self.ctx.svc_ctx());
    }

    fn deactivate(&mut self, mode: DeactivationMode) {
      self
        .machine
        .deactivate_driver(COIL, mode, &self.ctx.svc_ctx());
    }

    /// Set the power and deliver the `ConfigChanged` the run loop would emit, returning what reached the machine
    fn change_power(&mut self, power: Power) -> Vec<MachineMessage> {
      self.sent();
      self.ctx.base.config.set(&POWER, power);
      self
        .machine
        .on_event(&ConfigChanged(POWER.display().key), &self.ctx.sys_ctx());
      self.sent()
    }

    fn sent(&mut self) -> Vec<MachineMessage> {
      let mut sent = Vec::new();
      while let Ok(msg) = self.machine_rx.try_recv() {
        sent.push(msg);
      }
      sent
    }

    /// The driver commands sent to the machine, in order: each TL as sent over the wire, and each DL as `DL:<driver>`
    fn driver_commands(&mut self) -> Vec<String> {
      self
        .sent()
        .into_iter()
        .filter_map(|msg| match msg {
          MachineMessage::TriggerDriver {
            driver_id,
            mode,
            switch,
          } => {
            let command = TriggerDriverCommand::new(driver_id, mode, switch);
            Some(String::from_utf8(command.to_bytes()).unwrap())
          }
          MachineMessage::ConfigureDriver { driver_id, .. } => Some(format!("DL:{:X}", driver_id)),
          _ => None,
        })
        .collect()
    }
  }

  #[test]
  fn deactivate_disabled_disconnects_switch() {
    // TL control 2 turns the driver off and disconnects its switch. Control 0 would do the opposite and
    // connect it, leaving e.g. pops and slings live after the turn ends.
    let mut harness = Harness::new();
    harness.deactivate(DeactivationMode::Disabled);
    assert_eq!(harness.driver_commands(), vec!["TL:A,2,\r"]);
  }

  #[test]
  fn deactivate_virtual_switch_off() {
    let mut harness = Harness::new();
    harness.deactivate(DeactivationMode::VirtualSwitchOff);
    assert_eq!(harness.driver_commands(), vec!["TL:A,2,\r"]);
  }

  #[test]
  fn activate_automatic_connects_configured_switch() {
    let mut harness = Harness::new();
    harness.activate(ActivationMode::Automatic);
    assert_eq!(harness.driver_commands(), vec!["TL:A,0,12\r"]);
  }

  #[test]
  fn activate_automatic_without_a_trigger_switch_sends_none() {
    let mut harness = Harness::new();
    harness.configure(DriverMode::pulse().build());
    harness.activate(ActivationMode::Automatic);
    assert_eq!(harness.driver_commands(), vec!["DL:A", "TL:A,0,\r"]);
  }

  #[test]
  fn only_drivers_with_a_trigger_switch_are_switch_triggered() {
    let harness = Harness::new();
    let ctx = harness.ctx.svc_ctx();
    assert!(harness.machine.is_switch_triggered(COIL, &ctx));
    assert!(!harness.machine.is_switch_triggered("other", &ctx));
  }

  #[test]
  fn activate_tap_and_on() {
    let mut harness = Harness::new();
    harness.activate(ActivationMode::Tap);
    harness.activate(ActivationMode::VirtualSwitchOn);
    assert_eq!(harness.driver_commands(), vec!["TL:A,1,\r", "TL:A,3,\r"]);
  }

  #[test]
  fn a_tap_puts_a_switch_triggered_driver_back_to_automatic() {
    let mut harness = Harness::new();
    harness.activate(ActivationMode::Automatic);
    harness.activate(ActivationMode::Tap);
    assert_eq!(
      harness.driver_commands(),
      vec!["TL:A,0,12\r", "TL:A,1,\r", "TL:A,0,12\r"]
    );
  }

  #[test]
  fn configure_then_activate_stays_in_order() {
    let mut harness = Harness::new();
    harness.configure(
      DriverMode::pulse()
        .trigger_mode(DriverTriggerMode::Switch("other_sw"))
        .build(),
    );
    harness.activate(ActivationMode::Automatic);
    assert_eq!(harness.driver_commands(), vec!["DL:A", "TL:A,0,13\r"]);
  }

  #[test]
  fn configuring_tells_the_run_loop_the_new_mode() {
    let mut harness = Harness::new();
    harness.configure(DriverMode::long_pulse().build());

    let changes: Vec<_> = std::iter::from_fn(|| harness.app_rx.try_recv().ok())
      .filter_map(|msg| match msg {
        AppMessage::DriverModeChange(driver_id, mode) => Some((driver_id, mode)),
        _ => None,
      })
      .collect();
    assert!(matches!(changes[..], [(COIL_ID, DriverMode::LongPulse(_))]));
  }

  #[test]
  fn a_config_change_updates_only_drivers_using_the_key() {
    let mut harness = Harness::new();
    let sent = harness.change_power(Power::HALF);

    assert!(matches!(
      sent[..],
      [MachineMessage::UpdateDriverConfig {
        driver_id: COIL_ID,
        config: DriverConfig::Pulse { initial_pwm_power, .. }
      }] if initial_pwm_power == Power::HALF
    ));
  }

  #[test]
  fn a_config_change_resends_the_last_mode_sent() {
    // `ctx.drivers` still has the defined mode here, as it would while the run loop catches up
    let mut harness = Harness::new();
    harness.configure(
      DriverMode::long_pulse()
        .initial_pwm_power(HardwareValue::Config(POWER.clone()))
        .build(),
    );

    let sent = harness.change_power(Power::HALF);
    assert!(matches!(
      sent[..],
      [MachineMessage::UpdateDriverConfig {
        driver_id: COIL_ID,
        config: DriverConfig::LongPulse { initial_pwm_power, .. }
      }] if initial_pwm_power == Power::HALF
    ));
  }

  #[test]
  fn a_boot_is_counted_at_spawn() {
    let harness = Harness::new();
    assert_eq!(harness.counts(), vec![("boots", 1)]);
  }

  #[test]
  fn a_tap_counts_a_fire() {
    let mut harness = Harness::new();
    harness.activate(ActivationMode::Tap);
    assert_eq!(
      harness.counts(),
      vec![("boots", 1), ("driver_fires.coil", 1)]
    );
  }

  #[test]
  fn a_live_driver_counts_a_fire_when_its_switch_closes() {
    let mut harness = Harness::new();
    harness.activate(ActivationMode::Automatic);
    harness.switch(0x12, SwitchState::Closed);
    harness.switch(0x12, SwitchState::Open); // fires on closing only
    harness.switch(0x13, SwitchState::Closed); // another switch
    assert_eq!(
      harness.counts(),
      vec![("boots", 1), ("driver_fires_switch.coil", 1)]
    );
  }

  #[test]
  fn a_disabled_driver_counts_nothing() {
    let mut harness = Harness::new();
    harness.switch(0x12, SwitchState::Closed); // never activated
    harness.activate(ActivationMode::Automatic);
    harness.deactivate(DeactivationMode::Disabled);
    harness.switch(0x12, SwitchState::Closed);
    harness.activate(ActivationMode::Automatic);
    harness.configure(pulse_using_power()); // a DL disconnects the switch
    harness.switch(0x12, SwitchState::Closed);
    assert_eq!(harness.counts(), vec![("boots", 1)]);
  }

  #[test]
  fn an_inverted_trigger_counts_a_fire_when_its_switch_opens() {
    let mut harness = Harness::new();
    harness.configure(
      DriverMode::pulse()
        .trigger_mode(DriverTriggerMode::InvertedSwitch("sw"))
        .build(),
    );
    harness.activate(ActivationMode::Automatic);
    harness.switch(0x12, SwitchState::Closed);
    harness.switch(0x12, SwitchState::Open);
    assert_eq!(
      harness.counts(),
      vec![("boots", 1), ("driver_fires_switch.coil", 1)]
    );
  }

  #[test]
  fn minutes_on_are_counted_from_ticks() {
    let mut harness = Harness::new();
    for _ in 0..3 {
      harness
        .machine
        .on_tick(Duration::from_secs(25), &harness.ctx.sys_ctx());
    }
    assert_eq!(harness.counts(), vec![("boots", 1), ("minutes_on", 1)]);
  }

  impl Harness {
    /// Deliver the switch event the run loop would emit
    fn switch(&mut self, id: usize, state: SwitchState) {
      let switch = self.ctx.base.switches.by_id(&id).unwrap().clone();
      let ctx = self.ctx.sys_ctx();
      match state {
        SwitchState::Closed => self.machine.on_event(&SwitchClosed::new(switch), &ctx),
        SwitchState::Open => self.machine.on_event(&SwitchOpened::new(switch), &ctx),
      }
    }

    /// Every count recorded so far, by key
    fn counts(&self) -> Vec<(&'static str, u64)> {
      let mut counts: Vec<_> = self
        .ctx
        .base
        .metrics
        .take_batch()
        .counts
        .iter()
        .map(|delta| (delta.metric, delta.count))
        .collect();
      counts.sort();
      counts
    }
  }
}
