use std::any::Any;

use crate::*;

/// End an [`OpenPassthroughCommand`], so the port talks to the expansion boards again: a single NUL byte, with no
/// terminator. There's no response.
#[derive(Debug, Clone)]
pub struct ClosePassthroughCommand;

impl FastBinaryDispatch for ClosePassthroughCommand {
  fn to_bytes(&self) -> Vec<u8> {
    vec![0]
  }

  fn as_any(&self) -> &dyn Any {
    self
  }

  fn describe(&self) -> String {
    "<NUL>".into()
  }
}
