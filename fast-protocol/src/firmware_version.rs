use std::fmt::Display;
use std::str::FromStr;

/// A board's firmware version, as `ID:` reports it (`0.48`, `01.99`). Versions compare part by part as numbers, so
/// `0.48` is newer than `0.5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FirmwareVersion {
  pub major: u16,
  pub minor: u16,
}

impl FirmwareVersion {
  pub const fn new(major: u16, minor: u16) -> Self {
    Self { major, minor }
  }
}

impl FromStr for FirmwareVersion {
  type Err = InvalidFirmwareVersion;

  fn from_str(version: &str) -> Result<Self, Self::Err> {
    let invalid = || InvalidFirmwareVersion(version.to_string());
    let (major, minor) = version.trim().split_once('.').ok_or_else(invalid)?;
    Ok(Self {
      major: major.parse().map_err(|_| invalid())?,
      minor: minor.parse().map_err(|_| invalid())?,
    })
  }
}

impl Display for FirmwareVersion {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}.{:02}", self.major, self.minor)
  }
}

/// A firmware version that isn't `<major>.<minor>`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidFirmwareVersion(pub String);

impl Display for InvalidFirmwareVersion {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "\"{}\" isn't a firmware version", self.0)
  }
}

impl std::error::Error for InvalidFirmwareVersion {}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_major_and_minor() {
    assert_eq!("0.48".parse(), Ok(FirmwareVersion::new(0, 48)));
    assert_eq!("01.99".parse(), Ok(FirmwareVersion::new(1, 99)));
  }

  #[test]
  fn compares_parts_as_numbers() {
    let v = |s: &str| s.parse::<FirmwareVersion>().unwrap();
    assert!(v("0.48") > v("0.5"));
    assert!(v("0.48") >= v("0.48"));
    assert!(v("1.00") > v("0.99"));
  }

  #[test]
  fn rejects_what_isnt_a_version() {
    assert!("0".parse::<FirmwareVersion>().is_err());
    assert!("virtual".parse::<FirmwareVersion>().is_err());
    assert!("0.x".parse::<FirmwareVersion>().is_err());
  }

  #[test]
  fn displays_minor_as_two_digits() {
    assert_eq!(FirmwareVersion::new(0, 5).to_string(), "0.05");
    assert_eq!(FirmwareVersion::new(0, 48).to_string(), "0.48");
  }
}
