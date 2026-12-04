use crate::*;

/// Set multiple LEDs to entries of the color table in a single command (RI). Each LED shows its entry's color, set with
/// [`SetColorTableCommand`].
///
/// Like RC, it only changes an LED's color, and doesn't switch it on: see [`SetLedsFromTableBinaryCommand`].
///
/// LED indexes are `0x00`-`0x7F`, or `0x80`-`0xFF` for mapped LED sets created with `LM:`.
#[derive(Debug, Clone)]
pub struct SetLedsFromTableCommand {
  address: ExpAddress,
  /// Each LED's index, and the table entry it shows
  states: Vec<(u8, u8)>,
}

impl SetLedsFromTableCommand {
  pub fn new(address: ExpAddress, states: Vec<(u8, u8)>) -> Self {
    Self { address, states }
  }
}

impl FastStringDispatch for SetLedsFromTableCommand {
  fn to_string(&self) -> String {
    // https://fastpinball.com/fast-serial-protocol/exp/ri/
    let states_part = self
      .states
      .iter()
      .map(|(led_idx, entry)| format!("{:02X}{:02X}", led_idx, entry))
      .collect::<Vec<_>>()
      .join(",");
    format!("RI@{}:{}\r", self.address, states_part)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_request() {
    let result = SetLedsFromTableCommand::new(
      ExpAddress::new(0x48, None),
      vec![(0x01, 0x10), (0x04, 0x60), (0x10, 0x4E)],
    )
    .to_string();
    assert_eq!(result, "RI@48:0110,0460,104E\r");
  }
}
