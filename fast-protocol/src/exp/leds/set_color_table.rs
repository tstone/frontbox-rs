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

impl FastStringDispatch for SetColorTableCommand {
  fn to_string(&self) -> String {
    // https://fastpinball.com/fast-serial-protocol/exp/rt/
    // The entry and color are one 4-byte hex string, as in RS: `RT@84:4000FF00`
    format!(
      "RT@{:X}:{:02X}{}\r",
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
    let result = SetColorTableCommand::new(0x48, 0x40, Rgb::new(0xFF, 0xA5, 0x00)).to_string();
    assert_eq!(result, "RT@48:40FFA500\r");
  }

  #[test]
  fn test_request_pads_entry() {
    let result = SetColorTableCommand::new(0x48, 0x05, Rgb::black()).to_string();
    assert_eq!(result, "RT@48:05000000\r");
  }
}
