use crate::*;

/// Set one entry of the color table (RT). LEDs set from the table ([`SetLedsFromTableCommand`],
/// [`SetLedsFromTableBinaryCommand`]) show the entry's color, and LEDs already showing it change to the new one.
///
/// The table has 256 entries, `0x00`-`0xFF`. The board fills it with a standard palette when it powers on or resets.
#[derive(Debug, Clone)]
pub struct SetColorTableCommand {
  address: ExpAddress,
  entry: u8,
  color: Rgb,
}

impl SetColorTableCommand {
  pub fn new(address: ExpAddress, entry: u8, color: Rgb) -> Self {
    Self {
      address,
      entry,
      color,
    }
  }

  pub fn address(&self) -> ExpAddress {
    self.address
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
    format!(
      "RT@{}:{:02X},{}\r",
      self.address,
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
    let result = SetColorTableCommand::new(
      ExpAddress::new(0x48, None),
      0x40,
      Rgb::new(0xFF, 0xA5, 0x00),
    )
    .to_string();
    assert_eq!(result, "RT@48:40,FFA500\r");
  }

  #[test]
  fn test_request_pads_entry() {
    let result =
      SetColorTableCommand::new(ExpAddress::new(0x48, Some(1)), 0x05, Rgb::black()).to_string();
    assert_eq!(result, "RT@481:05,000000\r");
  }
}
