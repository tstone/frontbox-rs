use std::collections::HashMap;

use fast_protocol::{
  DriverConfig, DriverTriggerControlMode, FastBinaryDispatch, PowerFuses, PowerOutput,
  PowerVoltages, SetAllLedsCommand, SetColorTableCommand, SetLedsBinaryCommand,
  SetLedsFromTableBinaryCommand, SetMultipleLedsBinaryCommand, SwitchState,
};

use crate::app::app_message::AppMessage;
use crate::machine::driver_triggers::DriverTriggers;
use crate::machine::{DriverTrigger, MachineMessage, PowerFilterRead, PowerFilterReading};
use crate::prelude::*;

/// The state of a virtual machine's hardware: its switches, how each driver is configured and triggered, the
/// watchdog, and the EXP boards' LEDs and color tables. It's kept from the messages `MachineSystem` sends the machine,
/// following the rules FAST hardware does, so what it shows is what reached the hardware rather than what a system
/// asked for.
///
/// It has no channels or tasks. The virtual machine applies each message it receives and forwards the replies to the
/// app, and a test can do the same without tokio.
pub struct VirtualHardware {
  switches: HashMap<usize, VirtualSwitch>,
  switch_ids: HashMap<&'static str, usize>,
  /// Every switch slot on the IO network, wired or not, since a switch report covers them all
  switch_slots: usize,
  drivers: HashMap<usize, DriverRecord>,
  driver_ids: HashMap<&'static str, usize>,
  triggers: DriverTriggers,
  watchdog_enabled: bool,
  /// The color table entries set on each board (RT), by board address, as its breakouts share one. A board starts with
  /// FAST's standard palette, which isn't modelled.
  color_tables: HashMap<u8, HashMap<u8, Rgb>>,
  /// What each LED was last set to by RD, RC, or RB, by its board's breakout and index
  leds: HashMap<(ExpAddress, u8), LedState>,
  /// The color each breakout's LEDs were set to by RA, which names no LEDs, for those not set since
  all_leds: HashMap<ExpAddress, Rgb>,
  /// What a power filter board reports, on whichever breakout it's asked for
  power_filter: PowerFilterReading,
  /// Cleared once the app's connection to the hardware is lost, after which nothing passes either way
  connected: bool,
}

impl VirtualHardware {
  /// Hardware wired as the network describes, with every switch in its initial state (open if it has none), no driver
  /// configured, and the watchdog off
  pub fn new(io_network: &IoNetwork) -> Self {
    let switches: HashMap<usize, VirtualSwitch> = io_network
      .switches
      .iter()
      .map(|switch| {
        let inverted = switch
          .definition
          .config
          .as_ref()
          .is_some_and(|config| config.inverted);
        let closed = switch.definition.initial_state == Some(SwitchState::Closed);
        (switch.id, VirtualSwitch { inverted, closed })
      })
      .collect();
    let wired_slots = switches.keys().max().map_or(0, |id| id + 1);
    let board_slots = io_network
      .boards
      .iter()
      .map(|board| board.switch_count as usize)
      .sum();

    Self {
      switch_ids: io_network
        .switches
        .iter()
        .map(|s| (s.definition.name, s.id))
        .collect(),
      switches,
      switch_slots: wired_slots.max(board_slots),
      drivers: io_network
        .drivers
        .iter()
        .map(|d| (d.id, DriverRecord::default()))
        .collect(),
      driver_ids: io_network
        .drivers
        .iter()
        .map(|d| (d.definition.name, d.id))
        .collect(),
      triggers: DriverTriggers::default(),
      watchdog_enabled: false,
      color_tables: HashMap::new(),
      leds: HashMap::new(),
      all_leds: HashMap::new(),
      power_filter: PowerFilterReading {
        voltages: PowerVoltages {
          volts: PowerOutput::ALL.map(nominal_volts),
        },
        fuses: PowerFuses::ALL_INTACT,
      },
      connected: true,
    }
  }

  pub fn switch_id(&self, name: &str) -> Option<usize> {
    self.switch_ids.get(name).copied()
  }

  /// Whether the switch is closed, as the app sees it once any inversion is applied. `None` if there's no such switch.
  pub fn is_closed(&self, name: &str) -> Option<bool> {
    let id = self.switch_id(name)?;
    self.switches.get(&id).map(|switch| switch.closed)
  }

  /// The driver's state, or `None` if there's no such driver
  pub fn driver(&self, name: &str) -> Option<VirtualDriver> {
    let id = *self.driver_ids.get(name)?;
    let record = self.drivers.get(&id)?;
    Some(VirtualDriver {
      config: record.config.clone(),
      trigger: self.triggers.current_trigger(id),
      taps: record.taps,
    })
  }

  /// Whether the watchdog is running, so the hardware powers down drivers if it isn't fed
  pub fn watchdog_enabled(&self) -> bool {
    self.watchdog_enabled
  }

  /// The color an entry of a board's color table was set to, or `None` if it hasn't been set since the board came up
  pub fn color_table_entry(&self, board_address: u8, entry: u8) -> Option<Rgb> {
    self.color_tables.get(&board_address)?.get(&entry).copied()
  }

  /// What the LED at `index` on a board's breakout was last set to, or `None` if it hasn't been since the board came up
  pub fn led(&self, address: ExpAddress, index: u8) -> Option<VirtualLed> {
    match self.leds.get(&(address, index)) {
      Some(state) => Some(state.set_to),
      None => self.all_leds.get(&address).copied().map(VirtualLed::Color),
    }
  }

  /// The color the LED at `index` on a board's breakout shows, as sent. An LED set to a color table entry shows the
  /// color the entry had when it was set, as a board doesn't recolor LEDs when an entry changes. `None` if it hasn't
  /// been set since the board came up, or it was set to an entry that hadn't been.
  pub fn led_color(&self, address: ExpAddress, index: u8) -> Option<Rgb> {
    match self.leds.get(&(address, index)) {
      Some(state) => state.shows,
      None => self.all_leds.get(&address).copied(),
    }
  }

  /// Whether the app is still connected to the hardware
  pub fn connected(&self) -> bool {
    self.connected
  }

  /// Every switch's state as FAST reports it (SA): one per slot, before inversion
  pub fn switch_report(&self) -> Vec<SwitchState> {
    (0..self.switch_slots)
      .map(|id| {
        let raw_closed = self
          .switches
          .get(&id)
          .is_some_and(|switch| switch.closed != switch.inverted);
        if raw_closed {
          SwitchState::Closed
        } else {
          SwitchState::Open
        }
      })
      .collect()
  }

  /// Configure every driver from its mode, as the Neuron does before the app starts
  pub(crate) fn configure_drivers(&mut self, state: &AppState) {
    for driver in state.drivers.values() {
      if let Some(mode) = state.drivers.mode(driver.name) {
        self.apply(&MachineMessage::ConfigureDriver {
          driver_id: driver.id,
          config: mode.to_config(state),
        });
      }
    }
  }

  /// Apply a message as the hardware would, returning what the hardware sends back to the app
  pub(crate) fn apply(&mut self, message: &MachineMessage) -> Vec<AppMessage> {
    if !self.connected {
      return Vec::new();
    }

    match message {
      MachineMessage::WatchdogPing => self.watchdog_enabled = true,
      MachineMessage::WatchdogClear => self.watchdog_enabled = false,
      MachineMessage::RefreshSwitchState => {
        return vec![AppMessage::SyncSwitchStates(self.switch_report())];
      }
      MachineMessage::ConfigureDriver { driver_id, config } => {
        // a DL disconnects the driver from how it was triggered
        self.triggers.cleared(*driver_id);
        self.drivers.entry(*driver_id).or_default().config = Some(config.clone());
      }
      MachineMessage::UpdateDriverConfig { driver_id, config } => {
        // sent as a DL, but the machine triggers the driver again the way it was straight after
        self.drivers.entry(*driver_id).or_default().config = Some(config.clone());
      }
      MachineMessage::TriggerDriver {
        driver_id,
        mode,
        switch,
      } => {
        self.triggers.triggered(*driver_id, *mode, *switch);
        let record = self.drivers.entry(*driver_id).or_default();
        if matches!(mode, DriverTriggerControlMode::Manual) && record.can_fire() {
          record.taps += 1;
        }
      }
      MachineMessage::ReadPowerFilter { address } => {
        return vec![AppMessage::EmitEvent(
          None,
          EventBox::new(PowerFilterRead {
            address: *address,
            reading: Some(self.power_filter),
          }),
        )];
      }
      MachineMessage::Dispatch { command, .. } => self.apply_dispatch(command.as_ref()),
      // servos and board resets aren't modelled yet
      MachineMessage::Command { .. } => {}
    }
    Vec::new()
  }

  /// Apply an LED or color table command. Any other dispatch isn't modelled.
  fn apply_dispatch(&mut self, command: &(dyn FastBinaryDispatch + 'static)) {
    if let Some(set) = command.downcast_ref::<SetColorTableCommand>() {
      self
        .color_tables
        .entry(set.board_address())
        .or_default()
        .insert(set.entry(), set.color());
    } else if let Some(set) = command.downcast_ref::<SetLedsBinaryCommand>() {
      for (index, color) in set.states() {
        self
          .leds
          .insert((set.address(), *index), LedState::color(*color));
      }
    } else if let Some(set) = command.downcast_ref::<SetLedsFromTableBinaryCommand>() {
      let board_address = set.address().board_address;
      for (index, entry) in set.states() {
        let state = LedState {
          set_to: VirtualLed::Entry(*entry),
          shows: self.color_table_entry(board_address, *entry),
        };
        self.leds.insert((set.address(), *index), state);
      }
    } else if let Some(set) = command.downcast_ref::<SetMultipleLedsBinaryCommand>() {
      for index in set.indexes() {
        self
          .leds
          .insert((set.address(), *index), LedState::color(set.color()));
      }
    } else if let Some(set) = command.downcast_ref::<SetAllLedsCommand>() {
      self
        .leds
        .retain(|(address, _), _| *address != set.address());
      self.all_leds.insert(set.address(), set.color());
    }
  }

  /// Change a switch, as a ball or a player would, returning the event the hardware reports to the app. Nothing is
  /// reported if the switch is unknown or already in that state, or the app is disconnected.
  #[cfg(any(test, feature = "testing"))]
  pub(crate) fn set_switch(&mut self, switch_id: usize, state: SwitchState) -> Option<AppMessage> {
    let switch = self.switches.get_mut(&switch_id)?;
    let closed = matches!(state, SwitchState::Closed);
    if switch.closed == closed {
      return None;
    }
    switch.closed = closed;
    self
      .connected
      .then_some(AppMessage::SwitchStateChange(switch_id, state))
  }

  /// Blow or replace the fuse of a power filter board's output. A blown one reads no voltage.
  #[cfg(any(test, feature = "testing"))]
  pub(crate) fn set_fuse(&mut self, output: PowerOutput, intact: bool) {
    let bit = 1 << output.index();
    let reading = &mut self.power_filter;
    if intact {
      reading.fuses.0 |= bit;
      reading.voltages.volts[output.index()] = nominal_volts(output);
    } else {
      reading.fuses.0 &= !bit;
      reading.voltages.volts[output.index()] = 0.0;
    }
  }

  /// Lose the connection to the app, as pulling the USB cable would, returning what the machine tells the app. From
  /// then on the app's messages don't reach the hardware and switch changes aren't reported. The watchdog stops being
  /// fed, so it expires. Nothing is reported if it's already disconnected.
  #[cfg(any(test, feature = "testing"))]
  pub(crate) fn disconnect(&mut self) -> Option<AppMessage> {
    if !self.connected {
      return None;
    }
    self.connected = false;
    self.watchdog_enabled = false;
    Some(AppMessage::MachineDisconnected)
  }

  /// Reconnect to the app after a `disconnect`, returning what the machine tells the app. The hardware comes back as if
  /// it lost power while it was gone, the most it could have lost: no driver is configured or triggered, no LED is set,
  /// and the color tables are back to their standard palette. The machine
  /// brings it up again as it does at boot, which starts the watchdog and reads the switches. Nothing is reported if
  /// it's still connected.
  #[cfg(any(test, feature = "testing"))]
  pub(crate) fn reconnect(&mut self) -> Option<AppMessage> {
    if self.connected {
      return None;
    }
    self.connected = true;
    self
      .drivers
      .values_mut()
      .for_each(|driver| driver.config = None);
    self.triggers = DriverTriggers::default();
    self.color_tables.clear();
    self.leds.clear();
    self.all_leds.clear();
    self.watchdog_enabled = true;
    Some(AppMessage::MachineReconnected(self.switch_report()))
  }
}

/// A driver's state on the virtual hardware
#[derive(Debug, Clone)]
pub struct VirtualDriver {
  /// The configuration last sent to it, if any
  pub config: Option<DriverConfig>,
  pub trigger: DriverTrigger,
  /// How many times it fired from a tap. Taps sent before it was configured, or while it's disabled, don't count,
  /// since the hardware ignores them.
  pub taps: u32,
}

/// What an LED on the virtual hardware was last set to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VirtualLed {
  /// A color, as sent (RD, RB, RA)
  Color(Rgb),
  /// An entry of its board's color table (RC), showing the color the entry had when it was set
  Entry(u8),
}

/// What an LED was last set to, and the color that left it showing
#[derive(Debug, Clone, Copy)]
struct LedState {
  set_to: VirtualLed,
  /// `None` for an entry that hadn't been set, which shows a color from FAST's standard palette
  shows: Option<Rgb>,
}

impl LedState {
  fn color(color: Rgb) -> Self {
    Self {
      set_to: VirtualLed::Color(color),
      shows: Some(color),
    }
  }
}

struct VirtualSwitch {
  inverted: bool,
  /// As the app sees it, after inversion
  closed: bool,
}

#[derive(Default)]
struct DriverRecord {
  config: Option<DriverConfig>,
  taps: u32,
}

impl DriverRecord {
  fn can_fire(&self) -> bool {
    !matches!(self.config, None | Some(DriverConfig::Disabled))
  }
}

/// What a power filter board's output reads with its fuse intact
fn nominal_volts(output: PowerOutput) -> f32 {
  match output {
    PowerOutput::HighVoltage1 | PowerOutput::HighVoltage2 => 48.0,
    _ => 12.0,
  }
}

#[cfg(test)]
mod tests {
  use std::sync::LazyLock;
  use std::time::Duration;

  use fast_protocol::Power;

  use super::*;

  static START: LazyLock<SwitchDefinition> =
    LazyLock::new(|| SwitchDefinition::new("start").build());
  static TROUGH: LazyLock<SwitchDefinition> =
    LazyLock::new(|| SwitchDefinition::new("trough").inverted().build());
  static DOOR: LazyLock<SwitchDefinition> = LazyLock::new(|| {
    SwitchDefinition::new("door")
      .inverted()
      .initially_closed()
      .build()
  });
  static EJECT: LazyLock<DriverDefinition> =
    LazyLock::new(|| DriverDefinition::new("eject").build());

  const START_ID: usize = 0;
  const DOOR_ID: usize = 1;
  const TROUGH_ID: usize = 3;
  const EJECT_ID: usize = 0;

  fn hardware() -> VirtualHardware {
    VirtualHardware::new(&IoNetwork::new(vec![
      IoBoard::custom(8, 8, DriverVoltage::High)
        .wire_switch(START_ID as u16, &START)
        .wire_switch(DOOR_ID as u16, &DOOR)
        .wire_switch(TROUGH_ID as u16, &TROUGH)
        .wire_driver(EJECT_ID as u16, &EJECT),
    ]))
  }

  fn pulse() -> DriverConfig {
    DriverConfig::Pulse {
      switch: None,
      invert_switch: None,
      initial_pwm_length: Duration::from_millis(20),
      initial_pwm_power: Power::FULL,
      secondary_pwm_length: Duration::ZERO,
      secondary_pwm_power: Power::FULL,
      rest: Duration::ZERO,
    }
  }

  fn configure(hw: &mut VirtualHardware, config: DriverConfig) {
    hw.apply(&MachineMessage::ConfigureDriver {
      driver_id: EJECT_ID,
      config,
    });
  }

  fn trigger(hw: &mut VirtualHardware, mode: DriverTriggerControlMode, switch: Option<usize>) {
    hw.apply(&MachineMessage::TriggerDriver {
      driver_id: EJECT_ID,
      mode,
      switch,
    });
  }

  fn eject(hw: &VirtualHardware) -> VirtualDriver {
    hw.driver("eject").unwrap()
  }

  #[test]
  fn a_switch_starts_in_its_initial_state() {
    let hw = hardware();
    assert_eq!(hw.is_closed("door"), Some(true));
    // closed as the app sees it, so open as the hardware reads it
    assert_eq!(hw.switch_report()[DOOR_ID], SwitchState::Open);
  }

  #[test]
  fn it_starts_open_unconfigured_and_without_a_watchdog() {
    let hw = hardware();
    assert_eq!(hw.is_closed("start"), Some(false));
    assert_eq!(hw.is_closed("trough"), Some(false));
    assert!(eject(&hw).config.is_none());
    assert_eq!(eject(&hw).trigger, DriverTrigger::Off);
    assert!(!hw.watchdog_enabled());
  }

  #[test]
  fn unknown_names_are_none() {
    let hw = hardware();
    assert_eq!(hw.is_closed("nope"), None);
    assert!(hw.driver("nope").is_none());
  }

  #[test]
  fn a_switch_change_is_reported_once() {
    let mut hw = hardware();
    assert!(matches!(
      hw.set_switch(START_ID, SwitchState::Closed),
      Some(AppMessage::SwitchStateChange(START_ID, SwitchState::Closed))
    ));
    assert!(hw.set_switch(START_ID, SwitchState::Closed).is_none());
    assert_eq!(hw.is_closed("start"), Some(true));
  }

  #[test]
  fn an_unknown_switch_changes_nothing() {
    let mut hw = hardware();
    assert!(hw.set_switch(5, SwitchState::Closed).is_none());
    assert_eq!(hw.switch_report()[5], SwitchState::Open);
  }

  #[test]
  fn a_report_covers_every_slot_before_inversion() {
    let mut hw = hardware();
    hw.set_switch(START_ID, SwitchState::Closed);
    let report = hw.switch_report();
    assert_eq!(report.len(), 8);
    assert_eq!(report[START_ID], SwitchState::Closed);
    // open as the app sees it, so closed as the hardware reads it
    assert_eq!(report[TROUGH_ID], SwitchState::Closed);
    hw.set_switch(TROUGH_ID, SwitchState::Closed);
    assert_eq!(hw.switch_report()[TROUGH_ID], SwitchState::Open);
  }

  #[test]
  fn a_refresh_is_answered_with_a_report() {
    let mut hw = hardware();
    hw.set_switch(START_ID, SwitchState::Closed);
    let replies = hw.apply(&MachineMessage::RefreshSwitchState);
    let [AppMessage::SyncSwitchStates(states)] = replies.as_slice() else {
      panic!("expected one switch report");
    };
    assert_eq!(states, &hw.switch_report());
  }

  #[test]
  fn a_report_read_by_the_app_matches_the_hardware() {
    let mut hw = hardware();
    hw.set_switch(TROUGH_ID, SwitchState::Closed);
    let mut lookup = SwitchLookup::new(
      vec![
        IoAddressed {
          definition: &*START,
          assignment: IoAddress::new(0, 0),
          id: START_ID,
        },
        IoAddressed {
          definition: &*TROUGH,
          assignment: IoAddress::new(0, 3),
          id: TROUGH_ID,
        },
      ],
      Vec::new(),
    );
    lookup.update_switch_states(hw.switch_report());
    assert_eq!(lookup.is_closed("start"), Some(false));
    assert_eq!(lookup.is_closed("trough"), Some(true));
  }

  #[test]
  fn configuring_a_driver_leaves_it_off_until_triggered() {
    let mut hw = hardware();
    configure(&mut hw, pulse());
    assert!(matches!(
      eject(&hw).config,
      Some(DriverConfig::Pulse { .. })
    ));
    assert_eq!(eject(&hw).trigger, DriverTrigger::Off);

    trigger(&mut hw, DriverTriggerControlMode::Automatic, Some(START_ID));
    assert_eq!(
      eject(&hw).trigger,
      DriverTrigger::Automatic {
        switch: Some(START_ID)
      }
    );
  }

  #[test]
  fn configuring_an_automatic_driver_again_turns_it_off() {
    let mut hw = hardware();
    configure(&mut hw, pulse());
    trigger(&mut hw, DriverTriggerControlMode::Automatic, Some(START_ID));
    configure(&mut hw, pulse());
    assert_eq!(eject(&hw).trigger, DriverTrigger::Off);
  }

  #[test]
  fn updating_a_drivers_config_keeps_its_trigger() {
    let mut hw = hardware();
    configure(&mut hw, pulse());
    trigger(&mut hw, DriverTriggerControlMode::Automatic, Some(START_ID));
    hw.apply(&MachineMessage::UpdateDriverConfig {
      driver_id: EJECT_ID,
      config: DriverConfig::Disabled,
    });
    assert!(matches!(eject(&hw).config, Some(DriverConfig::Disabled)));
    assert_eq!(
      eject(&hw).trigger,
      DriverTrigger::Automatic {
        switch: Some(START_ID)
      }
    );
  }

  #[test]
  fn a_held_driver_is_on_until_turned_off() {
    let mut hw = hardware();
    configure(&mut hw, pulse());
    trigger(&mut hw, DriverTriggerControlMode::On, None);
    assert_eq!(eject(&hw).trigger, DriverTrigger::On);
    trigger(&mut hw, DriverTriggerControlMode::Off, None);
    assert_eq!(eject(&hw).trigger, DriverTrigger::Off);
  }

  #[test]
  fn a_tap_fires_only_a_configured_driver() {
    let mut hw = hardware();
    trigger(&mut hw, DriverTriggerControlMode::Manual, None);
    assert_eq!(eject(&hw).taps, 0, "not configured yet");

    configure(&mut hw, DriverConfig::Disabled);
    trigger(&mut hw, DriverTriggerControlMode::Manual, None);
    assert_eq!(eject(&hw).taps, 0, "disabled");

    configure(&mut hw, pulse());
    trigger(&mut hw, DriverTriggerControlMode::Manual, None);
    trigger(&mut hw, DriverTriggerControlMode::Manual, None);
    assert_eq!(eject(&hw).taps, 2);
  }

  #[test]
  fn a_tap_leaves_an_automatic_driver_automatic() {
    let mut hw = hardware();
    configure(&mut hw, pulse());
    trigger(&mut hw, DriverTriggerControlMode::Automatic, Some(START_ID));
    trigger(&mut hw, DriverTriggerControlMode::Manual, None);
    assert_eq!(
      eject(&hw).trigger,
      DriverTrigger::Automatic {
        switch: Some(START_ID)
      }
    );
  }

  #[test]
  fn a_disconnect_is_reported_once_and_expires_the_watchdog() {
    let mut hw = hardware();
    hw.apply(&MachineMessage::WatchdogPing);
    assert!(matches!(
      hw.disconnect(),
      Some(AppMessage::MachineDisconnected)
    ));
    assert!(hw.disconnect().is_none());
    assert!(!hw.connected());
    assert!(!hw.watchdog_enabled());
  }

  #[test]
  fn once_disconnected_messages_dont_reach_the_hardware() {
    let mut hw = hardware();
    hw.disconnect();
    configure(&mut hw, pulse());
    hw.apply(&MachineMessage::WatchdogPing);
    assert!(eject(&hw).config.is_none());
    assert!(!hw.watchdog_enabled());
    assert!(hw.apply(&MachineMessage::RefreshSwitchState).is_empty());
  }

  #[test]
  fn once_disconnected_switch_changes_arent_reported() {
    let mut hw = hardware();
    hw.disconnect();
    assert!(hw.set_switch(START_ID, SwitchState::Closed).is_none());
    assert_eq!(hw.is_closed("start"), Some(true));
  }

  #[test]
  fn a_reconnect_comes_back_as_after_a_power_loss_and_reports_the_switches() {
    let mut hw = hardware();
    configure(&mut hw, pulse());
    trigger(&mut hw, DriverTriggerControlMode::On, None);
    assert!(hw.reconnect().is_none(), "still connected");

    hw.disconnect();
    hw.set_switch(START_ID, SwitchState::Closed);
    let Some(AppMessage::MachineReconnected(states)) = hw.reconnect() else {
      panic!("expected a reconnect");
    };
    assert_eq!(states, hw.switch_report());
    assert_eq!(states[START_ID], SwitchState::Closed);
    assert!(hw.connected());
    assert!(hw.watchdog_enabled());
    assert!(eject(&hw).config.is_none());
    assert_eq!(eject(&hw).trigger, DriverTrigger::Off);
  }

  #[test]
  fn the_watchdog_runs_from_a_ping_until_cleared() {
    let mut hw = hardware();
    hw.apply(&MachineMessage::WatchdogPing);
    assert!(hw.watchdog_enabled());
    hw.apply(&MachineMessage::WatchdogClear);
    assert!(!hw.watchdog_enabled());
  }
}
