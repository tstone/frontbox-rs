use crate::*;

/// Connect the port straight through to the device on one of the active board's breakouts (EB), the board set with
/// [`SetActiveBoardCommand`]. Everything sent after it goes to that device, and its responses come back, until a
/// [`ClosePassthroughCommand`].
#[derive(Debug, Clone)]
pub struct OpenPassthroughCommand {
  breakout: u8,
}

impl OpenPassthroughCommand {
  pub fn new(breakout: u8) -> Self {
    Self { breakout }
  }
}

impl FastStringDispatch for OpenPassthroughCommand {
  fn to_string(&self) -> String {
    format!("EB:{:02X}\r", self.breakout)
  }
}

impl FastCommand for OpenPassthroughCommand {
  fn prefix(&self) -> &'static str {
    "eb"
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_request() {
    assert_eq!(OpenPassthroughCommand::new(1).to_string(), "EB:01\r");
  }
}
