use itertools::Itertools;
use std::collections::{BTreeMap, HashMap};
use std::ops::{Deref, DerefMut};

use crate::prelude::*;

/// Every light on the machine by name, and the planes they're placed on, for finding them by [`LightQ`]
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LightLookup {
  by_name: HashMap<String, Light>,
  configs: HashMap<String, LedConfiguration>,
  /// How each LED's color is sent, keyed the way the hardware sets LEDs: (board and breakout, index)
  #[serde(skip)] // redundant with by_name for web console
  outputs: HashMap<(ExpAddress, u8), LedOutput>,
  /// The corrections lights are given, besides [`LIGHTS_CORRECTION`], one of each name
  #[serde(skip)]
  corrections: Vec<ColorCorrection>,
  /// What the app was given, for finding one by name
  #[serde(skip)]
  planes: Vec<&'static ReferencePlane>,
}

impl LightLookup {
  /// The LEDs on the expansion boards, and a light for each driver powering a bulb (one with a
  /// [`bulb`](DriverDefinition::bulb))
  pub fn new(
    boards: &Vec<ResolvedExpansionBoard>,
    drivers: &[IoAddressed<DriverDefinition>],
  ) -> Self {
    let mut by_name = HashMap::new();
    let mut configs = HashMap::new();
    let mut outputs: HashMap<(ExpAddress, u8), LedOutput> = HashMap::new();
    let mut corrections: Vec<ColorCorrection> = Vec::new();

    for board in boards {
      for (port_index, port) in board.led_ports.iter().enumerate() {
        for led in &port.leds {
          let address = LedAddress::new(led.assignment, port_index as u8, led.id as u8);
          let config = led.definition.config.as_ref();

          // 0 is LIGHTS_CORRECTION, and the rest are `corrections` from 1
          let correction = match config.and_then(|config| config.correction.as_ref()) {
            None => 0,
            Some(correction) => {
              let index = corrections
                .iter()
                .position(|known| known.name() == correction.name())
                .unwrap_or_else(|| {
                  corrections.push(correction.clone());
                  corrections.len() - 1
                });
              index + 1
            }
          };
          let output = outputs.entry((address.exp, address.index)).or_default();
          output.order = config
            .map(|config| config.channel_order)
            .unwrap_or_default();
          for channel in channels_used(led.definition.channels) {
            output.channels[channel as usize] = ChannelCorrection {
              correction,
              gain: led.definition.channels == LedChannels::Rgb,
            };
          }

          by_name.insert(
            led.definition.name.to_string(),
            Light {
              name: led.definition.name.to_string(),
              address: LightAddress::Exp {
                led: address,
                channels: led.definition.channels,
              },
              tags: led.definition.tags.clone(),
              location: led.definition.location,
              color: None,
            },
          );

          led
            .definition
            .config
            .as_ref()
            .and_then(|config| configs.insert(led.definition.name.to_string(), config.clone()));
        }
      }
    }

    for addressed in drivers {
      let definition = &addressed.definition;
      let Some(bulb) = definition.bulb else {
        continue;
      };
      by_name.insert(
        definition.name.to_string(),
        Light {
          name: definition.name.to_string(),
          address: LightAddress::Driver {
            driver: definition.name,
          },
          tags: definition.tags.clone(),
          location: definition.location,
          color: Some(bulb),
        },
      );
    }

    Self {
      by_name,
      configs,
      outputs,
      corrections,
      planes: Vec::new(),
    }
  }

  pub fn by_name(&self, name: &str) -> Option<&Light> {
    self.by_name.get(name)
  }

  pub fn by_tag<T: Tag + 'static>(&self) -> Vec<&Light> {
    self
      .by_name
      .values()
      .filter(|light| {
        light
          .tags
          .iter()
          .any(|tag| <dyn Tag>::as_any(&**tag).is::<T>())
      })
      .collect()
  }

  pub fn add_plane(&mut self, plane: &'static ReferencePlane) {
    self.planes.push(plane);
  }

  /// A plane added to the app, by its name
  pub fn plane(&self, name: &str) -> Option<&'static ReferencePlane> {
    self.planes.iter().find(|plane| plane.name == name).copied()
  }

  fn matches(&self, query: &LightQ, light: &Light) -> bool {
    match query {
      LightQ::Every => true,
      LightQ::Name(name) => light.name == *name,
      LightQ::Names(names) => names.contains(&light.name),
      LightQ::Tag(tag) => light.has_tag_named(tag),
      LightQ::And(qs) => qs.iter().all(|q| self.matches(q, light)),
      LightQ::Or(qs) => qs.iter().any(|q| self.matches(q, light)),
      LightQ::Location(plane, region) => self
        .plane(plane)
        .zip(light.location)
        .is_some_and(|(plane, location)| region.within(plane.to_relative(location))),
      LightQ::Reverse(other) => self.matches(other, light),
      LightQ::Skip(other, _) => self.query_iter(other).contains(light),
      LightQ::Take(other, _) => self.query_iter(other).contains(light),
    }
  }

  pub fn query_iter<'a>(&'a self, query: &'a LightQ) -> Box<dyn Iterator<Item = &'a Light> + 'a> {
    match query {
      LightQ::Name(name) => Box::new(self.by_name.get(name).into_iter()),
      LightQ::Names(names) => Box::new(names.iter().filter_map(|n| self.by_name.get(n))),
      // A light several of them reach comes once, at the first of them
      LightQ::Or(queries) => Box::new(
        queries
          .iter()
          .flat_map(|q| self.query_iter(q))
          .unique_by(|light| light.name.as_str()),
      ),
      LightQ::Skip(other, n) => Box::new(self.query_iter(other).skip(*n)),
      LightQ::Take(other, n) => Box::new(self.query_iter(other).take(*n)),
      LightQ::Reverse(other) => {
        let mut items: Vec<_> = self.query_iter(other).collect();
        items.reverse();
        Box::new(items.into_iter())
      }
      _ => {
        let mut matches: Vec<&Light> = self
          .by_name
          .values()
          .filter_map(|light| {
            if self.matches(query, light) {
              Some(light)
            } else {
              None
            }
          })
          .collect();

        // For other non-ordered results (e.g. by take) sort by hardware address to maintain consistent order
        matches.sort_by_key(|light| light.address.hardware_order());
        Box::new(matches.into_iter())
      }
    }
  }

  pub fn config(&self, name: &'static str) -> Option<&LedConfiguration> {
    self
      .by_name
      .get(name)
      .and_then(|light| self.configs.get(&light.name))
  }

  /// Every correction a light uses, [`LIGHTS_CORRECTION`] first
  pub fn corrections(&self) -> impl Iterator<Item = &ColorCorrection> {
    std::iter::once(&*LIGHTS_CORRECTION).chain(&self.corrections)
  }

  /// The current values of [`corrections`](Self::corrections), in the same order, for [`wire_color`](Self::wire_color)
  pub(crate) fn resolve_corrections(
    &self,
    config: &ConfigCollection,
  ) -> Vec<ColorCorrectionValues> {
    self
      .corrections()
      .map(|correction| correction.resolve(config))
      .collect()
  }

  /// `color` as it's sent to the LED at `index` on a board's breakout: corrected, then in its channel order. An LED
  /// that isn't defined is taken as an RGB light with the default channel order and [`LIGHTS_CORRECTION`].
  /// `corrections` are from [`resolve_corrections`](Self::resolve_corrections).
  pub(crate) fn wire_color(
    &self,
    address: ExpAddress,
    index: u8,
    color: Rgb,
    corrections: &[ColorCorrectionValues],
  ) -> Rgb {
    self
      .outputs
      .get(&(address, index))
      .copied()
      .unwrap_or_default()
      .wire_color(color, corrections)
  }

  /// Each board, by its address, with the ways its RGB lights' colors are sent: one of each, in the order of the LEDs
  /// first sent that way. Single-channel lights are left out, as an address they share shows a mix of brightnesses.
  pub(crate) fn rgb_outputs_by_board(&self) -> BTreeMap<u8, BoardOutputs> {
    let mut boards: BTreeMap<u8, BoardOutputs> = BTreeMap::new();
    let rgb = self
      .outputs
      .iter()
      .filter(|(_, output)| output.is_rgb())
      .sorted_by_key(|(key, _)| **key);
    for ((address, _), output) in rgb {
      let board = boards.entry(address.board_address).or_default();
      if !board.addresses.contains(address) {
        board.addresses.push(*address);
      }
      if !board.outputs.contains(output) {
        board.outputs.push(*output);
      }
    }
    boards
  }

  /// The index of every LED defined on a board's breakout, in order
  pub(crate) fn indexes_on(&self, address: ExpAddress) -> impl Iterator<Item = u8> {
    let mut indexes: Vec<u8> = self
      .outputs
      .keys()
      .filter(|(exp, _)| *exp == address)
      .map(|(_, index)| *index)
      .collect();
    indexes.sort();
    indexes.into_iter()
  }

  /// (LED address, first light, second light) for each pair of lights that use a channel of the same LED address. An
  /// RGB light uses all three.
  pub(crate) fn shared_channels(&self) -> Vec<(LedAddress, String, String)> {
    let mut shared = Vec::new();
    for (led, lights) in self.by_led_address() {
      let mut users: [Option<&str>; 3] = [None, None, None];
      for light in lights {
        let LightAddress::Exp { channels, .. } = &light.address else {
          continue;
        };
        for channel in channels_used(*channels) {
          let user = &mut users[channel as usize];
          match user {
            Some(first) => shared.push((led.clone(), first.to_string(), light.name.clone())),
            None => *user = Some(light.name.as_str()),
          }
        }
      }
    }
    // an RGB light sharing with another reaches it on more than one channel
    shared.dedup();
    shared
  }

  /// (LED address, light) for each light given a channel order on an LED address with single-channel lights. A
  /// single-channel light names a channel by its position on the wire, which reordering would move.
  pub(crate) fn reordered_single_channels(&self) -> Vec<(LedAddress, String)> {
    let mut reordered = Vec::new();
    for (led, lights) in self.by_led_address() {
      let has_single = lights.iter().any(|light| {
        matches!(
          light.address,
          LightAddress::Exp {
            channels: LedChannels::One(_),
            ..
          }
        )
      });
      if !has_single {
        continue;
      }
      for light in lights {
        let order = self
          .configs
          .get(&light.name)
          .map(|config| config.channel_order)
          .unwrap_or_default();
        if order != ChannelOrder::default() {
          reordered.push((led.clone(), light.name.clone()));
        }
      }
    }
    reordered
  }

  /// The lights on each LED address, in hardware order, with a light's name breaking ties
  fn by_led_address(&self) -> Vec<(LedAddress, Vec<&Light>)> {
    let mut lights: Vec<&Light> = self
      .by_name
      .values()
      .filter(|light| light.address.led().is_some())
      .collect();
    lights.sort_by(|a, b| {
      (a.address.hardware_order(), &a.name).cmp(&(b.address.hardware_order(), &b.name))
    });
    lights
      .into_iter()
      .chunk_by(|light| light.address.led().cloned())
      .into_iter()
      .filter_map(|(led, lights)| led.map(|led| (led, lights.collect())))
      .collect()
  }
}

impl Deref for LightLookup {
  type Target = HashMap<String, Light>;

  fn deref(&self) -> &Self::Target {
    &self.by_name
  }
}

impl DerefMut for LightLookup {
  fn deref_mut(&mut self) -> &mut Self::Target {
    &mut self.by_name
  }
}

fn channels_used(channels: LedChannels) -> Vec<LedChannel> {
  match channels {
    LedChannels::Rgb => LedChannel::ALL.to_vec(),
    LedChannels::One(channel) => vec![channel],
  }
}

/// How an LED address's color is sent
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LedOutput {
  order: ChannelOrder,
  /// Red, green, and blue, before reordering. Single-channel lights on one address can each have their own.
  channels: [ChannelCorrection; 3],
}

impl LedOutput {
  /// `color` as it's sent: corrected, then in its channel order. `corrections` are from
  /// [`LightLookup::resolve_corrections`].
  pub(crate) fn wire_color(&self, color: Rgb, corrections: &[ColorCorrectionValues]) -> Rgb {
    let channel = |channel: usize, value: u8| {
      let ChannelCorrection { correction, gain } = self.channels[channel];
      let values = corrections
        .get(correction)
        .copied()
        .unwrap_or(ColorCorrectionValues::NONE);
      if gain {
        values.channel_to(channel, value, u8::MAX)
      } else {
        values.brightness_to(value, u8::MAX)
      }
    };
    self.order.reorder(Rgb::new(
      channel(0, color.r),
      channel(1, color.g),
      channel(2, color.b),
    ))
  }

  /// Whether it's an RGB light's: no channel is a single-channel light's brightness
  fn is_rgb(&self) -> bool {
    self.channels.iter().all(|channel| channel.gain)
  }
}

/// A board's breakouts with RGB lights, and the ways their colors are sent. See [`LightLookup::rgb_outputs_by_board`].
#[derive(Debug, Default)]
pub(crate) struct BoardOutputs {
  pub addresses: Vec<ExpAddress>,
  pub outputs: Vec<LedOutput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChannelCorrection {
  /// Into [`LightLookup::corrections`]
  correction: usize,
  /// Whether its gain applies: it's part of an RGB light's color, not a single-channel light's brightness
  gain: bool,
}

impl Default for ChannelCorrection {
  fn default() -> Self {
    Self {
      correction: 0,
      gain: true,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(frontbox_derive::Tag)]
  struct Insert;
  #[derive(frontbox_derive::Tag)]
  struct Lane;

  /// Lights named by their (board, breakout, index)
  fn lookup(addresses: &[(u8, Option<u8>, u8)]) -> LightLookup {
    let mut lights = LightLookup::default();
    for &(board, breakout, index) in addresses {
      let name = format!("{board}.{}.{index}", breakout.unwrap_or(0));
      let address = LightAddress::rgb(LedAddress::new(ExpAddress::new(board, breakout), 0, index));
      lights.insert(
        name.clone(),
        Light {
          name,
          address,
          ..Default::default()
        },
      );
    }
    lights
  }

  fn names<'a>(lights: &'a LightLookup, query: &'a LightQ) -> Vec<&'a str> {
    lights
      .query_iter(query)
      .map(|light| light.name.as_str())
      .collect()
  }

  #[test]
  fn lights_come_in_hardware_order() {
    let lights = lookup(&[
      (2, Some(0), 0),
      (1, Some(1), 1),
      (1, Some(1), 0),
      (1, Some(0), 5),
    ]);
    assert_eq!(
      names(&lights, &LightQ::every()),
      ["1.0.5", "1.1.0", "1.1.1", "2.0.0"]
    );
  }

  #[test]
  fn hardware_order_holds_on_board_zero() {
    let lights = lookup(&[(0, None, 2), (0, None, 0), (0, None, 1)]);
    assert_eq!(
      names(&lights, &LightQ::every()),
      ["0.0.0", "0.0.1", "0.0.2"]
    );
  }

  #[test]
  fn a_tag_comes_in_hardware_order() {
    let mut lights = lookup(&[(2, Some(0), 0), (1, Some(1), 0), (1, Some(0), 5)]);
    for name in ["2.0.0", "1.0.5"] {
      lights.get_mut(name).unwrap().tags.push(Box::new(Insert));
    }
    lights.get_mut("1.1.0").unwrap().tags.push(Box::new(Lane));
    assert_eq!(
      names(&lights, &LightQ::Tag("Insert".into())),
      ["1.0.5", "2.0.0"]
    );
  }

  #[test]
  fn or_runs_a_query_at_a_time_and_reaches_a_light_once() {
    let mut lights = lookup(&[(2, Some(0), 0), (1, Some(1), 0), (1, Some(0), 5)]);
    for name in ["2.0.0", "1.1.0"] {
      lights.get_mut(name).unwrap().tags.push(Box::new(Lane));
    }
    for name in ["1.0.5", "1.1.0"] {
      lights.get_mut(name).unwrap().tags.push(Box::new(Insert));
    }
    let lane_first = LightQ::Or(vec![
      LightQ::Tag("Lane".into()),
      LightQ::Tag("Insert".into()),
    ]);
    assert_eq!(names(&lights, &lane_first), ["1.1.0", "2.0.0", "1.0.5"]);
  }

  #[test]
  fn names_come_in_the_order_given() {
    let lights = lookup(&[(1, Some(0), 0), (1, Some(0), 1), (1, Some(0), 2)]);
    let query = LightQ::names(["1.0.2", "1.0.0", "1.0.1"]);
    assert_eq!(names(&lights, &query), ["1.0.2", "1.0.0", "1.0.1"]);
  }

  #[test]
  fn a_tag_no_light_has_reaches_none() {
    let lights = lookup(&[(1, Some(0), 0)]);
    assert!(names(&lights, &LightQ::Tag("Insert".into())).is_empty());
  }

  #[test]
  fn a_driver_with_a_bulb_is_a_light() {
    static LAMP: std::sync::LazyLock<DriverDefinition> = std::sync::LazyLock::new(|| {
      DriverDefinition::light("lamp")
        .color(Rgb::new(255, 0, 0))
        .build()
    });
    static COIL: std::sync::LazyLock<DriverDefinition> =
      std::sync::LazyLock::new(|| DriverDefinition::new("coil").build());
    let network = IoNetwork::new(vec![
      IoBoard::cabinet()
        .wire_driver(0, &LAMP)
        .wire_driver(1, &COIL),
    ]);

    let lights = LightLookup::new(&vec![], &network.drivers);
    let lamp = lights.by_name("lamp").unwrap();
    assert_eq!(lamp.address, LightAddress::Driver { driver: "lamp" });
    assert_eq!(lamp.color, Some(Rgb::new(255, 0, 0)));
    assert!(lights.by_name("coil").is_none());
  }

  #[test]
  fn driver_lights_come_after_leds() {
    let mut lights = lookup(&[(1, Some(0), 0)]);
    lights.insert(
      "lamp".into(),
      Light {
        name: "lamp".into(),
        address: LightAddress::Driver { driver: "lamp" },
        ..Default::default()
      },
    );
    assert_eq!(names(&lights, &LightQ::every()), ["1.0.0", "lamp"]);
  }

  fn led(index: u8) -> LedAddress {
    LedAddress::new(ExpAddress::new(1, Some(0)), 0, index)
  }

  fn insert(lights: &mut LightLookup, name: &str, led: LedAddress, channels: LedChannels) {
    let address = LightAddress::Exp { led, channels };
    lights.insert(
      name.into(),
      Light {
        name: name.into(),
        address,
        ..Default::default()
      },
    );
  }

  #[test]
  fn lights_on_different_channels_share_nothing() {
    let mut lights = LightLookup::default();
    insert(&mut lights, "a", led(0), LedChannels::One(LedChannel::R));
    insert(&mut lights, "b", led(0), LedChannels::One(LedChannel::B));
    insert(&mut lights, "c", led(1), LedChannels::Rgb);
    assert!(lights.shared_channels().is_empty());
  }

  #[test]
  fn two_lights_on_one_channel_share_it() {
    let mut lights = LightLookup::default();
    insert(&mut lights, "a", led(0), LedChannels::One(LedChannel::G));
    insert(&mut lights, "b", led(0), LedChannels::One(LedChannel::G));
    assert_eq!(
      lights.shared_channels(),
      vec![(led(0), "a".to_string(), "b".to_string())]
    );
  }

  #[test]
  fn an_rgb_light_shares_every_channel() {
    let mut lights = LightLookup::default();
    insert(&mut lights, "a", led(0), LedChannels::Rgb);
    insert(&mut lights, "b", led(0), LedChannels::One(LedChannel::B));
    insert(&mut lights, "c", led(0), LedChannels::Rgb);
    assert_eq!(
      lights.shared_channels(),
      vec![
        (led(0), "a".to_string(), "b".to_string()),
        (led(0), "a".to_string(), "c".to_string()),
      ]
    );
  }

  static REORDERED: std::sync::LazyLock<LedDefinition> = std::sync::LazyLock::new(|| {
    LedDefinition::channels()
      .r(LedDefinition::single("plain"))
      .g(LedDefinition::single("reordered").channel_order(ChannelOrder::GRB))
      .build()
  });
  static REORDERED_RGB: std::sync::LazyLock<LedDefinition> = std::sync::LazyLock::new(|| {
    LedDefinition::single("rgb")
      .channel_order(ChannelOrder::GRB)
      .build()
  });

  #[test]
  fn a_channel_order_on_single_channel_lights_is_reported() {
    let board = ExpBoard::fp_exp0061(JumperState::Open, JumperState::Open).wire_led_port(
      1,
      LedPort::ws2812().leds(vec![&*REORDERED, &*REORDERED_RGB]),
    );
    let lights = LightLookup::new(&Hardware::resolve_expansion_boards(&vec![board]), &[]);

    let reordered = lights.reordered_single_channels();
    assert_eq!(reordered.len(), 1);
    assert!(reordered[0].1.contains("reordered"));
    assert_eq!(reordered[0].0.index, 0);
  }

  static HALF_GREEN: std::sync::LazyLock<ColorCorrection> = std::sync::LazyLock::new(|| {
    ColorCorrection::new("Test Half Green")
      .gamma(1.0)
      .gains(1.0, 0.5, 1.0)
  });
  static HALF_LEVEL: std::sync::LazyLock<ColorCorrection> = std::sync::LazyLock::new(|| {
    ColorCorrection::new("Test Half Level")
      .gamma(1.0)
      .gains(0.0, 0.0, 0.0)
      .level(0.5)
  });
  static CORRECTED_RGB: std::sync::LazyLock<LedDefinition> = std::sync::LazyLock::new(|| {
    LedDefinition::single("corrected_rgb")
      .channel_order(ChannelOrder::GRB)
      .correction(&HALF_GREEN)
      .build()
  });
  static CORRECTED_CHANNELS: std::sync::LazyLock<LedDefinition> = std::sync::LazyLock::new(|| {
    LedDefinition::channels()
      .r(LedDefinition::single("half_level").correction(&HALF_LEVEL))
      .g(LedDefinition::single("lights_corrected"))
      .build()
  });

  /// The lights on one port, and the corrections they're set to now
  fn corrected(leds: Vec<&'static LedDefinition>) -> (LightLookup, Vec<ColorCorrectionValues>) {
    let board = ExpBoard::fp_exp0061(JumperState::Open, JumperState::Open)
      .wire_led_port(1, LedPort::ws2812().leds(leds));
    let lights = LightLookup::new(&Hardware::resolve_expansion_boards(&vec![board]), &[]);
    let corrections = lights.resolve_corrections(&ConfigCollection::default());
    (lights, corrections)
  }

  fn led_of(lights: &LightLookup, name: &str) -> LedAddress {
    let name = LedDefinition::child_name(Box::leak(name.into()), 0);
    lights
      .by_name(&name)
      .unwrap()
      .address
      .led()
      .unwrap()
      .clone()
  }

  #[test]
  fn an_rgb_light_is_corrected_then_reordered() {
    let (lights, corrections) = corrected(vec![&*CORRECTED_RGB]);
    let led = led_of(&lights, "corrected_rgb");
    assert_eq!(
      lights.wire_color(led.exp, led.index, Rgb::new(255, 255, 255), &corrections),
      Rgb::new(128, 255, 255)
    );
  }

  #[test]
  fn single_channel_lights_on_one_address_take_their_own_correction_without_gains() {
    let (lights, corrections) = corrected(vec![&*CORRECTED_CHANNELS]);
    let led = led_of(&lights, "half_level");
    assert_eq!(
      lights.wire_color(led.exp, led.index, Rgb::new(255, 255, 0), &corrections),
      Rgb::new(128, 255, 0)
    );
    assert_eq!(
      lights
        .corrections()
        .map(ColorCorrection::name)
        .collect::<Vec<_>>(),
      ["Lights", "Test Half Level"]
    );
  }

  #[test]
  fn an_undefined_led_takes_the_lights_correction() {
    let (lights, corrections) = corrected(vec![&*CORRECTED_RGB]);
    let led = led_of(&lights, "corrected_rgb");
    // sent as it is, not with the half green of the defined LED
    assert_eq!(
      lights.wire_color(led.exp, 200, Rgb::new(128, 128, 128), &corrections),
      Rgb::new(128, 128, 128)
    );
  }

  #[test]
  fn reverse_is_hardware_order_backwards() {
    let lights = lookup(&[(1, Some(0), 5), (1, Some(1), 0), (2, Some(0), 0)]);
    assert_eq!(
      names(&lights, &LightQ::every().reverse()),
      ["2.0.0", "1.1.0", "1.0.5"]
    );
  }
}
