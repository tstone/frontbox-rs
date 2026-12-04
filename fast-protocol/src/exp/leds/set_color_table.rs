use std::any::Any;

use crate::*;

/// Set one entry of a board's color table (RT). LEDs set from the table ([`SetLedsFromTableCommand`],
/// [`SetLedsFromTableBinaryCommand`]) take the entry's color when they're set: an LED already set to the entry keeps
/// the color it had until it's set again.
///
/// The table is the board's, shared by its breakouts, so it's addressed to the board alone. It has 256 entries,
/// `0x00`-`0xFF`, which the board fills with a standard palette when it powers on or resets.
#[derive(Debug, Clone)]
pub struct SetColorTableCommand {
  board_address: u8,
  entry: u8,
  color: Rgb,
}

impl SetColorTableCommand {
  pub fn new(board_address: u8, entry: u8, color: Rgb) -> Self {
    Self {
      board_address,
      entry,
      color,
    }
  }

  pub fn board_address(&self) -> u8 {
    self.board_address
  }

  pub fn entry(&self) -> u8 {
    self.entry
  }

  pub fn color(&self) -> Rgb {
    self.color
  }
}

impl FastBinaryDispatch for SetColorTableCommand {
  fn to_bytes(&self) -> Vec<u8> {
    // https://fastpinball.com/fast-serial-protocol/exp/rt/
    let mut bytes = format!("RT@{:X}:", self.board_address).into_bytes();
    bytes.extend([self.entry, self.color.r, self.color.g, self.color.b]);
    bytes
  }

  fn as_any(&self) -> &dyn Any {
    self
  }

  fn describe(&self) -> String {
    format!(
      "RT@{:X}:{:02X}{}",
      self.board_address,
      self.entry,
      self.color.to_hex()
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_request() {
    let result = SetColorTableCommand::new(0x84, 0x40, Rgb::new(0x00, 0xFF, 0x00)).to_bytes();
    let mut expected = b"RT@84:".to_vec();
    expected.extend([0x40, 0x00, 0xFF, 0x00]);
    assert_eq!(result, expected);
  }

  #[test]
  fn test_describe() {
    let result = SetColorTableCommand::new(0x48, 0x05, Rgb::new(0xFF, 0xA5, 0x00)).describe();
    assert_eq!(result, "RT@48:05FFA500");
  }
}
