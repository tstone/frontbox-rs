use fast_protocol::{PowerFuses, PowerOutput, PowerVoltages};

/// What a FAST Smart Power Filter Board (FP-PWR-0007) reported about its six outputs
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PowerFilterReading {
  pub voltages: PowerVoltages,
  pub fuses: PowerFuses,
}

impl PowerFilterReading {
  pub fn volts(&self, output: PowerOutput) -> f32 {
    self.voltages.get(output)
  }

  /// Whether the output has voltage. One without voltage most likely has a blown fuse, but it reads the same while
  /// whatever feeds it is off, such as a coin door interlock cutting the high voltage.
  pub fn is_fuse_intact(&self, output: PowerOutput) -> bool {
    self.fuses.is_intact(output)
  }

  /// The outputs without voltage
  pub fn blown_fuses(&self) -> impl Iterator<Item = PowerOutput> + '_ {
    self.fuses.blown()
  }
}
