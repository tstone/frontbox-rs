use super::{binary_frames, describe_binary};
use crate::*;
use std::any::Any;

/// Set multiple LEDs to entries of the color table in a single command, binary encoded (RC). Each LED shows its
/// entry's color, set with [`SetColorTableCommand`].
///
/// It only changes an LED's color, and doesn't switch it on: an LED is switched on by a color sent directly (RA, RD),
/// even black. After a board resets its LEDs are off, so one only set by entry stays dark until then.
///
/// LED indexes are `0x00`-`0x7F`, or `0x80`-`0xFF` for mapped LED sets created with `LM:`.
#[derive(Debug, Clone)]
pub struct SetLedsFromTableBinaryCommand {
  address: ExpAddress,
  /// Each LED's index, and the table entry it shows
  states: Vec<(u8, u8)>,
}

impl SetLedsFromTableBinaryCommand {
  pub fn new(address: ExpAddress, states: Vec<(u8, u8)>) -> Self {
    Self { address, states }
  }

  pub fn address(&self) -> ExpAddress {
    self.address
  }

  pub fn states(&self) -> &[(u8, u8)] {
    &self.states
  }
}

impl FastBinaryDispatch for SetLedsFromTableBinaryCommand {
  fn to_bytes(&self) -> Vec<u8> {
    // https://fastpinball.com/fast-serial-protocol/exp/rc/
    binary_frames(
      "RC",
      self.address,
      &self.states,
      |payload, (led_idx, entry)| payload.extend([*led_idx, *entry]),
    )
  }

  fn as_any(&self) -> &dyn Any {
    self
  }

  fn describe(&self) -> String {
    describe_binary(
      "RC",
      self.address,
      self
        .states
        .iter()
        .map(|(led_idx, entry)| format!("{:02X}{:02X}", led_idx, entry)),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_request() {
    let result = SetLedsFromTableBinaryCommand::new(
      ExpAddress::new(0x48, None),
      vec![(0x01, 0x10), (0x04, 0x60), (0x10, 0x4E)],
    )
    .to_bytes();

    let mut expected = b"RC@48:".to_vec();
    expected.extend([0x03, 0x01, 0x10, 0x04, 0x60, 0x10, 0x4E]);
    assert_eq!(result, expected);
  }

  #[test]
  fn test_describe() {
    let result = SetLedsFromTableBinaryCommand::new(
      ExpAddress::new(0x48, Some(1)),
      vec![(0x01, 0x10), (0x7A, 0xFF)],
    )
    .describe();
    assert_eq!(result, "RC@481:0110,7AFF");
  }

  #[test]
  fn test_request_splits_over_max_count() {
    let states = (0..130).map(|i| (i as u8, 0x00)).collect();
    let result = SetLedsFromTableBinaryCommand::new(ExpAddress::new(0x48, None), states).to_bytes();

    // Two frames: 127 LEDs then 3 LEDs, each LED being 2 bytes
    assert_eq!(result.len(), (6 + 1 + 127 * 2) + (6 + 1 + 3 * 2));
    assert_eq!(&result[..7], b"RC@48:\x7F");
    let second = 6 + 1 + 127 * 2;
    assert_eq!(&result[second..second + 8], b"RC@48:\x03\x7F");
  }
}
