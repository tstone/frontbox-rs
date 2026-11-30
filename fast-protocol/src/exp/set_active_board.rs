use crate::*;

/// Make a board the active one, so commands sent without an `@` address go to it (EA). There's no response.
#[derive(Debug, Clone)]
pub struct SetActiveBoardCommand {
  address: u8,
}

impl SetActiveBoardCommand {
  pub fn new(address: u8) -> Self {
    Self { address }
  }
}

impl FastStringDispatch for SetActiveBoardCommand {
  fn to_string(&self) -> String {
    format!("EA:{:X}\r", self.address)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_request() {
    assert_eq!(SetActiveBoardCommand::new(0x48).to_string(), "EA:48\r");
  }
}
