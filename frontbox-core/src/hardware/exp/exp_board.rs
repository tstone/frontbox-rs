use std::collections::HashMap;

use crate::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum FastExpansionBoardModels {
  Neuron,
  FpExp0051,
  FpExp0061,
  FpExp0071,
  FpExp0081,
  FpExp0091,
  FpExp1313,
  Custom,
}

impl FastExpansionBoardModels {
  /// The name the board gives in answer to `ID@<address>:` (`ID:EXP FP-EXP-0081  0.48`), to check it's the board
  /// configured at its address. `None` for a board whose name isn't known, which isn't checked.
  pub fn id_name(&self) -> Option<&'static str> {
    match self {
      FastExpansionBoardModels::Neuron => Some("FP-EXP-2000"),
      FastExpansionBoardModels::FpExp0051 => Some("FP-EXP-0051"),
      FastExpansionBoardModels::FpExp0061 => Some("FP-EXP-0061"),
      FastExpansionBoardModels::FpExp0071 => Some("FP-EXP-0071"),
      FastExpansionBoardModels::FpExp0081 => Some("FP-EXP-0081"),
      FastExpansionBoardModels::FpExp0091 => Some("FP-EXP-0091"),
      FastExpansionBoardModels::FpExp1313 => Some("FP-EXP-1313"),
      FastExpansionBoardModels::Custom => None,
    }
  }
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct ExpBoard {
  pub address: u8,
  pub breakout: Option<u8>,
  pub hardware_led_port_count: Option<u8>,
  pub led_ports: HashMap<u8, LedPort>,
  pub model: FastExpansionBoardModels,
  /// The breakout a power filter board is wired to, if any
  pub power_filter: Option<u8>,
  /// The revision printed on the PCB, where it's known (the Neuron's; see [`ExpBoard::neuron`])
  pub pcb_revision: Option<u8>,
}

/// The first Neuron PCB revision whose LED ports can be resized with `ER:`. Earlier ones answer `ER:` as if they took
/// it, on any firmware, but keep each port at 32 LEDs.
pub const NEURON_RESIZABLE_LED_PORTS_REVISION: u8 = 7;

#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ResolvedExpansionBoard {
  pub address: u8,
  pub breakout: Option<u8>,
  pub led_ports: Vec<ResolvedLedPort>,
  pub model: FastExpansionBoardModels,
  /// As the board reported it at boot. `None` for a breakout, whose firmware isn't the board's and may not be EXP's.
  pub firmware_version: Option<String>,
  /// The breakout a power filter board is wired to, if any
  pub power_filter: Option<u8>,
}

impl ResolvedExpansionBoard {
  /// Where its power filter board is, if it has one
  pub fn power_filter_address(&self) -> Option<ExpAddress> {
    self
      .power_filter
      .map(|breakout| ExpAddress::new(self.address, Some(breakout)))
  }
}

impl ExpBoard {
  pub fn new(
    address: &'static str,
    led_port_count: Option<u8>,
    breakout: Option<u8>,
    model: FastExpansionBoardModels,
  ) -> Self {
    Self {
      address: u8::from_str_radix(address, 16).unwrap(),
      breakout,
      hardware_led_port_count: led_port_count,
      led_ports: HashMap::new(),
      model,
      power_filter: None,
      pcb_revision: None,
    }
  }

  /// Whether every LED port is fixed at 32 LEDs, because `ER:` can't resize them: a Neuron before revision 7
  pub fn has_fixed_led_ports(&self) -> bool {
    self.model == FastExpansionBoardModels::Neuron
      && self
        .pcb_revision
        .is_none_or(|revision| revision < NEURON_RESIZABLE_LED_PORTS_REVISION)
  }

  /// Wire a FAST Smart Power Filter Board (FP-PWR-0007) to one of the board's breakouts, numbered as on the PCB. On
  /// the Neuron it's the cable from the filter board's "Neuron Monitoring" connector. The framework reads it every 10
  /// seconds; see `PowerFilterSystem`.
  pub fn wire_power_filter(mut self, breakout: u8) -> Self {
    if breakout == 0 {
      panic!(
        "A power filter board goes on a breakout of board {:X}, numbered from 1 as on the PCB",
        self.address
      );
    }
    if let Some(wired) = self.power_filter {
      panic!(
        "Board {:X} already has a power filter board on breakout {}",
        self.address, wired
      );
    }
    self.power_filter = Some(breakout);
    self
  }

  /// The Neuron's own LED ports and breakouts. `silkscreen` is the model and revision printed on its PCB
  /// (`"FP-CPU-2000-7"`): revisions differ in ways the board can't be asked about. From revision 7, a port can have up
  /// to 128 LEDs, as on other EXP boards; before it, each port is fixed at 32.
  pub fn neuron(silkscreen: &str) -> Self {
    let revision = silkscreen
      .strip_prefix("FP-CPU-2000-")
      .and_then(|revision| revision.parse::<u8>().ok())
      .unwrap_or_else(|| {
        panic!(
          "\"{silkscreen}\" isn't a Neuron's silkscreen. Give the model and revision printed on its PCB, as \"FP-CPU-2000-7\""
        )
      });
    let mut board = Self::new("48", Some(4), None, FastExpansionBoardModels::Neuron);
    board.pcb_revision = Some(revision);
    board
  }

  /// 2 DC motors, 128 LEDs
  pub fn fp_exp0051(jumper_0: JumperState, jumper_1: JumperState) -> Self {
    let address = match (jumper_0, jumper_1) {
      // TODO: confirm
      (JumperState::Open, JumperState::Open) => "D0",
      (JumperState::Closed, JumperState::Open) => "D1",
      (JumperState::Open, JumperState::Closed) => "D2",
      (JumperState::Closed, JumperState::Closed) => "D3",
    };

    Self::new(address, Some(4), None, FastExpansionBoardModels::FpExp0051)
  }

  /// 2 stepper, 128 LEDs
  pub fn fp_exp0061(jumper_0: JumperState, jumper_1: JumperState) -> Self {
    let address = match (jumper_0, jumper_1) {
      (JumperState::Open, JumperState::Open) => "90",
      (JumperState::Closed, JumperState::Open) => "91",
      (JumperState::Open, JumperState::Closed) => "92",
      (JumperState::Closed, JumperState::Closed) => "93",
    };

    Self::new(address, Some(4), None, FastExpansionBoardModels::FpExp0061)
  }

  /// 4 servos, 128 LEDs
  pub fn fp_exp0071(jumper_0: JumperState, jumper_1: JumperState) -> Self {
    let address = match (jumper_0, jumper_1) {
      (JumperState::Open, JumperState::Open) => "B4",
      (JumperState::Closed, JumperState::Open) => "B5",
      (JumperState::Open, JumperState::Closed) => "B6",
      (JumperState::Closed, JumperState::Closed) => "B7",
    };

    Self::new(address, Some(4), None, FastExpansionBoardModels::FpExp0071)
  }

  /// 256 LEDs
  pub fn fp_exp0081(jumper_0: JumperState, jumper_1: JumperState) -> Self {
    let address = match (jumper_0, jumper_1) {
      (JumperState::Open, JumperState::Open) => "84",
      (JumperState::Closed, JumperState::Open) => "85",
      (JumperState::Open, JumperState::Closed) => "86",
      (JumperState::Closed, JumperState::Closed) => "87",
    };

    Self::new(address, Some(8), None, FastExpansionBoardModels::FpExp0081)
  }

  pub fn fp_exp0091(jumper_0: JumperState, jumper_1: JumperState) -> Self {
    let address = match (jumper_0, jumper_1) {
      (JumperState::Open, JumperState::Open) => "88",
      (JumperState::Closed, JumperState::Open) => "89",
      (JumperState::Open, JumperState::Closed) => "8A",
      (JumperState::Closed, JumperState::Closed) => "8B",
    };

    Self::new(address, Some(4), None, FastExpansionBoardModels::FpExp0091)
  }

  /// shaker motor
  pub fn fp_exp1313(jumper_0: JumperState, jumper_1: JumperState) -> Self {
    let address = match (jumper_0, jumper_1) {
      (JumperState::Open, JumperState::Open) => "30",
      (JumperState::Closed, JumperState::Open) => "31",
      (JumperState::Open, JumperState::Closed) => "32",
      (JumperState::Closed, JumperState::Closed) => "33",
    };

    Self::new(address, None, None, FastExpansionBoardModels::FpExp1313)
  }

  /// * `port_num` reflects the port printed on the PCB. e.g. "PORT 1" on the PCB is specified as `1` here
  pub fn wire_led_port(mut self, port_num: u8, port: LedPort) -> Self {
    // Verify this port is valid
    let Some(port_count) = self.hardware_led_port_count else {
      panic!(
        "Cannot add LED port to board {:X} because it does not support LED ports",
        self.address
      );
    };

    if port_num == 0 || port_num > port_count {
      panic!(
        "LED port {} is not on board {:X}, which has ports 1-{} (port numbers match the PCB, starting at 1)",
        port_num, self.address, port_count
      );
    }

    // ports are stored 0-based
    let port_idx = port_num - 1;
    if self.led_ports.contains_key(&port_idx) {
      panic!(
        "LED port {} is already occupied on board {:X}",
        port_num, self.address
      );
    }

    self.led_ports.insert(port_idx, port);
    self
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumperState {
  Open,
  Closed,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ports_are_stored_zero_based() {
    let board = ExpBoard::neuron("FP-CPU-2000-6")
      .wire_led_port(2, LedPort::ws2812())
      .wire_led_port(1, LedPort::ws2812());
    assert!(board.led_ports.contains_key(&0));
    assert!(board.led_ports.contains_key(&1));
  }

  #[test]
  #[should_panic(expected = "already occupied")]
  fn panics_on_duplicate_port() {
    ExpBoard::neuron("FP-CPU-2000-6")
      .wire_led_port(1, LedPort::ws2812())
      .wire_led_port(1, LedPort::ws2812());
  }

  #[test]
  #[should_panic(expected = "starting at 1")]
  fn panics_on_port_zero() {
    ExpBoard::neuron("FP-CPU-2000-6").wire_led_port(0, LedPort::ws2812());
  }

  #[test]
  #[should_panic(expected = "has ports 1-4")]
  fn panics_on_port_past_hardware_count() {
    ExpBoard::neuron("FP-CPU-2000-6").wire_led_port(5, LedPort::ws2812());
  }

  #[test]
  fn a_neuron_before_revision_7_has_fixed_led_ports() {
    assert!(ExpBoard::neuron("FP-CPU-2000-6").has_fixed_led_ports());
    assert!(!ExpBoard::neuron("FP-CPU-2000-7").has_fixed_led_ports());
    assert!(!ExpBoard::fp_exp0081(JumperState::Open, JumperState::Open).has_fixed_led_ports());
  }

  #[test]
  #[should_panic(expected = "isn't a Neuron's silkscreen")]
  fn a_silkscreen_without_a_revision_panics() {
    ExpBoard::neuron("FP-CPU-2000");
  }
}
