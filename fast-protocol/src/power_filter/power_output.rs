/// One of the six fused outputs of a power filter board, in the order the board reports them
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PowerOutput {
  HighVoltage1,
  HighVoltage2,
  Cabinet,
  Backbox,
  Playfield,
  Cpu,
}

impl PowerOutput {
  pub const ALL: [PowerOutput; 6] = [
    PowerOutput::HighVoltage1,
    PowerOutput::HighVoltage2,
    PowerOutput::Cabinet,
    PowerOutput::Backbox,
    PowerOutput::Playfield,
    PowerOutput::Cpu,
  ];

  /// Its position in the board's reports, from 0
  pub fn index(self) -> usize {
    self as usize
  }

  /// One of the two high voltage outputs, for coils, which a coin door interlock cuts
  pub fn is_high_voltage(self) -> bool {
    matches!(self, PowerOutput::HighVoltage1 | PowerOutput::HighVoltage2)
  }

  /// Its name as the board's documentation gives it
  pub fn label(self) -> &'static str {
    match self {
      PowerOutput::HighVoltage1 => "HV 1",
      PowerOutput::HighVoltage2 => "HV 2",
      PowerOutput::Cabinet => "Cabinet",
      PowerOutput::Backbox => "Backbox",
      PowerOutput::Playfield => "Playfield",
      PowerOutput::Cpu => "CPU",
    }
  }
}
