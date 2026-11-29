use std::borrow::Cow;

use crate::prelude::*;

#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SingleLedDefinition {
  pub name: Cow<'static, str>,
  pub channels: LedChannels,
  pub config: Option<LedConfiguration>,
  #[cfg_attr(feature = "ts", ts(type = "Array<string>"))]
  pub tags: Vec<Box<dyn Tag>>,
  #[cfg_attr(feature = "ts", ts(type = "[number, number, number] | null"))]
  pub location: Option<Vec3>,
}

impl SingleLedDefinition {
  pub fn q(&self) -> LightQ {
    LightQ::name(self.name.clone())
  }
}

impl HardwareDefinition for SingleLedDefinition {
  fn name(&self) -> Cow<'static, str> {
    self.name.clone()
  }

  fn tags(&self) -> Vec<Box<dyn Tag>> {
    self.tags.clone()
  }

  fn location(&self) -> Option<Vec3> {
    self.location
  }
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LedConfiguration {
  pub channel_order: ChannelOrder,
  /// `None` uses [`LIGHTS_CORRECTION`]
  #[serde(serialize_with = "correction_name")]
  #[cfg_attr(feature = "ts", ts(type = "string | null"))]
  pub correction: Option<ColorCorrection>,
}

/// A correction is shown by its name
fn correction_name<S: serde::Serializer>(
  correction: &Option<ColorCorrection>,
  serializer: S,
) -> Result<S::Ok, S::Error> {
  match correction {
    Some(correction) => serializer.serialize_some(correction.name()),
    None => serializer.serialize_none(),
  }
}
