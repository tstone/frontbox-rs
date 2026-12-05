use std::borrow::Cow;
use std::time::Duration;

use crate::prelude::*;
use fast_protocol::SwitchState;

#[derive(Debug, Clone)]
pub struct SwitchDefinition {
  pub name: &'static str,
  pub tags: Vec<Box<dyn Tag>>,
  pub location: Option<Vec3>,
  pub config: Option<SwitchConfig>,
  /// The state the switch should be in when the machine boots, as the app sees it (after inversion). The virtual
  /// machine starts the switch in this state, and on hardware a switch found otherwise at boot is reported in
  /// `BootSwitchMisalignmentFound`. `None` for a switch with no expected state, such as one a ball may rest on.
  pub initial_state: Option<SwitchState>,
  /// It isn't hit in most games (tilt, slam, the coin door, a feature that's hard to reach), so games going by without
  /// it isn't a sign it's broken
  pub infrequently_hit: bool,
}

impl SwitchDefinition {
  pub fn new(name: &'static str) -> SwitchDefinitionBuilder {
    SwitchDefinitionBuilder::new(name)
  }

  pub fn q(&self) -> SwitchQ {
    SwitchQ::name(self.name)
  }

  /// Counts the switch's closings, keyed `switch_hits.<name>`. Leaks the key, so build it once per switch at boot.
  pub(crate) fn hits_counter(&self) -> Counter {
    let key = Box::leak(format!("switch_hits.{}", self.name).into_boxed_str());
    Counter::new(self.name, "Times the switch closed")
      .key(key)
      .category("Switches")
  }
}

impl HardwareDefinition for SwitchDefinition {
  fn name(&self) -> Cow<'static, str> {
    Cow::Borrowed(self.name)
  }

  fn tags(&self) -> Vec<Box<dyn Tag>> {
    self.tags.clone()
  }

  fn location(&self) -> Option<Vec3> {
    self.location
  }
}

impl Into<&'static str> for SwitchDefinition {
  fn into(self) -> &'static str {
    self.name
  }
}

pub struct SwitchDefinitionBuilder {
  name: &'static str,
  tags: Vec<Box<dyn Tag>>,
  location: Option<Vec3>,
  config: Option<SwitchConfig>,
  initial_state: Option<SwitchState>,
  infrequently_hit: bool,
}

impl SwitchDefinitionBuilder {
  pub fn new(name: &'static str) -> Self {
    Self {
      name,
      tags: Vec::new(),
      location: None,
      config: None,
      initial_state: None,
      infrequently_hit: false,
    }
  }

  pub fn tag(mut self, tag: impl Tag + 'static) -> Self {
    self.tags.push(Box::new(tag));
    self
  }

  pub fn tags(mut self, tags: impl IntoIterator<Item = Box<dyn Tag>>) -> Self {
    self.tags.extend(tags);
    self
  }

  pub fn location(mut self, location: Vec3) -> Self {
    self.location = Some(location);
    self
  }

  pub fn config(mut self, config: SwitchConfig) -> Self {
    self.config = Some(config);
    self
  }

  pub fn inverted(mut self) -> Self {
    self.config_mut().inverted = true;
    self
  }

  pub fn debounce_close(mut self, debounce: Duration) -> Self {
    self.config_mut().debounce_close = Some(debounce);
    self
  }

  pub fn debounce_open(mut self, debounce: Duration) -> Self {
    self.config_mut().debounce_open = Some(debounce);
    self
  }

  /// Convenience for setting both open/close debounce to the same value.
  pub fn debounce(mut self, debounce: Duration) -> Self {
    let cfg = self.config_mut();
    cfg.debounce_close = Some(debounce);
    cfg.debounce_open = Some(debounce);
    self
  }

  /// The switch should be closed when the machine boots, such as a coin door switch held by the shut door. See
  /// `SwitchDefinition::initial_state`.
  pub fn initially_closed(mut self) -> Self {
    self.initial_state = Some(SwitchState::Closed);
    self
  }

  /// The switch should be open when the machine boots, so one found closed is likely stuck, such as a flipper button.
  /// See `SwitchDefinition::initial_state`.
  pub fn initially_open(mut self) -> Self {
    self.initial_state = Some(SwitchState::Open);
    self
  }

  /// It isn't hit in most games, such as the tilt bob, the slam tilt, the coin door, or a switch on a feature that's
  /// hard to reach. It's left out of the switches the operator menu lists as dead switches.
  pub fn infrequently_hit(mut self) -> Self {
    self.infrequently_hit = true;
    self
  }

  fn config_mut(&mut self) -> &mut SwitchConfig {
    self.config.get_or_insert_with(SwitchConfig::default)
  }

  pub fn build(self) -> SwitchDefinition {
    SwitchDefinition {
      name: self.name,
      tags: self.tags,
      location: self.location,
      config: self.config,
      initial_state: self.initial_state,
      infrequently_hit: self.infrequently_hit,
    }
  }
}

// serde_as must come before the derive, or the Duration fields serialize as { secs, nanos }
#[serde_with::serde_as]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SwitchConfig {
  pub inverted: bool,
  #[serde_as(as = "Option<serde_with::DurationMilliSeconds<u64>>")]
  #[cfg_attr(feature = "ts", ts(type = "number | null"))]
  pub debounce_close: Option<Duration>,
  #[serde_as(as = "Option<serde_with::DurationMilliSeconds<u64>>")]
  #[cfg_attr(feature = "ts", ts(type = "number | null"))]
  pub debounce_open: Option<Duration>,
}

impl Default for SwitchConfig {
  fn default() -> Self {
    Self {
      inverted: false,
      debounce_close: None,
      debounce_open: None,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn switch_config_serializes_debounce_as_milliseconds() {
    let config = SwitchConfig {
      inverted: false,
      debounce_close: Some(Duration::from_millis(10)),
      debounce_open: None,
    };

    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(json["debounce_close"], serde_json::json!(10));
    assert_eq!(json["debounce_open"], serde_json::Value::Null);
  }
}
