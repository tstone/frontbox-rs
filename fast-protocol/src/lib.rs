mod common;
mod error;
mod event_response;
pub mod exp;
mod fast_command;
mod firmware_version;
pub mod net;
pub mod power_filter;
mod raw_response;

pub use crate::common::ProcessedResponse;
pub use crate::exp::prelude::*;
pub use crate::fast_command::*;
pub use crate::firmware_version::*;
pub use crate::net::prelude::*;
pub use crate::power_filter::prelude::*;
pub use crate::raw_response::RawResponse;
pub use error::FastResponseError;
pub use event_response::*;

#[derive(Debug, Clone)]
pub enum FastAddress {
  Io(u8),
  Exp(ExpAddress),
}
