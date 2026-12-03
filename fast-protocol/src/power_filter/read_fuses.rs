use crate::*;

/// Read which of the power filter board's outputs have voltage (IF), e.g. `IF:3F` when all six do. An output without
/// voltage most likely has a blown fuse.
#[derive(Debug, Clone)]
pub struct ReadFusesCommand;

impl FastStringDispatch for ReadFusesCommand {
  fn to_string(&self) -> String {
    "IF:\r".into()
  }
}

impl FastQuery for ReadFusesCommand {
  type Response = PowerFuses;

  fn prefix(&self) -> &'static str {
    "if"
  }

  fn parse(&self, raw: RawResponse) -> Result<Self::Response, FastResponseError> {
    let mask =
      u8::from_str_radix(raw.payload.trim(), 16).map_err(|_| FastResponseError::InvalidFormat)?;
    if mask > PowerFuses::ALL_INTACT.0 {
      return Err(FastResponseError::InvalidFormat);
    }
    Ok(PowerFuses(mask))
  }
}

/// Which of a power filter board's outputs have voltage: bit 0 for the first output in [`PowerOutput::ALL`], and so
/// on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PowerFuses(pub u8);

impl PowerFuses {
  pub const ALL_INTACT: PowerFuses = PowerFuses(0x3F);

  /// Whether the output has voltage, so its fuse is intact
  pub fn is_intact(&self, output: PowerOutput) -> bool {
    self.0 & (1 << output.index()) != 0
  }

  /// The outputs without voltage
  pub fn blown(&self) -> impl Iterator<Item = PowerOutput> + '_ {
    PowerOutput::ALL
      .into_iter()
      .filter(|output| !self.is_intact(*output))
  }
}

impl Default for PowerFuses {
  fn default() -> Self {
    Self::ALL_INTACT
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn parse(payload: &str) -> Result<PowerFuses, FastResponseError> {
    ReadFusesCommand.parse(RawResponse {
      prefix: "IF".into(),
      payload: payload.into(),
      ..Default::default()
    })
  }

  #[test]
  fn all_intact() {
    assert_eq!(parse("3F").unwrap().blown().count(), 0);
  }

  #[test]
  fn lists_outputs_without_voltage() {
    let fuses = parse("3B").unwrap();
    assert_eq!(fuses.blown().collect::<Vec<_>>(), [PowerOutput::Cabinet]);
  }

  #[test]
  fn rejects_more_than_six_outputs() {
    assert_eq!(parse("7F"), Err(FastResponseError::InvalidFormat));
  }
}
