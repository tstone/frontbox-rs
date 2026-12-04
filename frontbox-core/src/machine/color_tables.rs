use std::collections::HashMap;
use std::sync::LazyLock;

use crate::prelude::*;

/// The EXP boards' color tables (RT): colors an app uses often, so an LED showing one is set by its entry (RC, 2 bytes)
/// rather than by its color (RD, 4 bytes).
///
/// A board is sent colors as its LEDs take them, corrected and in their channel order, so its table has each color as
/// it's sent to each kind of RGB light on the board. Entries are in a fixed order, by kind of light then color, so when
/// a correction changes only the entries' colors do. An LED takes an entry's color when it's set to it, and keeps it
/// when the entry changes, so LEDs are sent again after their entries are (the light manager sends every LED again when
/// a correction changes or the machine reconnects).
///
/// A board has one table, shared by its breakouts.
#[derive(Default)]
pub(crate) struct ColorTables {
  colors: Vec<Rgb>,
  /// By board address
  boards: HashMap<u8, BoardTable>,
}

impl ColorTables {
  /// Fill the tables with `colors`, in place of any before. Returns the entries to send, by board address.
  pub fn use_colors(
    &mut self,
    colors: Vec<Rgb>,
    lights: &LightLookup,
    config: &ConfigCollection,
  ) -> Vec<(u8, u8, Rgb)> {
    self.colors = colors;
    self.refresh(lights, config)
  }

  /// Work out each entry's color again, as corrections or [`COLOR_TABLES`] may have changed. Returns the entries whose
  /// color changed, by board address. While [`COLOR_TABLES`] is off the tables are empty, so every LED is set by color.
  pub fn refresh(&mut self, lights: &LightLookup, config: &ConfigCollection) -> Vec<(u8, u8, Rgb)> {
    if self.colors.is_empty() || !config.get(&COLOR_TABLES) {
      // nothing is sent: the boards keep their entries, but no LED is set to one
      self.boards.clear();
      return Vec::new();
    }
    let corrections = lights.resolve_corrections(config);
    let mut changed = Vec::new();
    for (board_address, outputs) in lights.rgb_outputs_by_board() {
      let entries: Vec<Rgb> = outputs
        .iter()
        .flat_map(|output| {
          self
            .colors
            .iter()
            .map(|color| output.wire_color(*color, &corrections))
        })
        .take(TABLE_SIZE)
        .collect();
      if outputs.len() * self.colors.len() > TABLE_SIZE {
        log::warn!(
          target: "frontbox::machine",
          "Board {board_address:X} has {} kinds of RGB light, which with {} colors don't fit in its color table of {TABLE_SIZE}. Some are left out.",
          outputs.len(),
          self.colors.len(),
        );
      }

      let prior = self.boards.get(&board_address).map(|table| &table.entries);
      for (entry, color) in entries.iter().enumerate() {
        if prior.and_then(|prior| prior.get(entry)) != Some(color) {
          changed.push((board_address, entry as u8, *color));
        }
      }

      let mut by_color = HashMap::new();
      for (entry, color) in entries.iter().enumerate() {
        by_color.entry(*color).or_insert(entry as u8);
      }
      self
        .boards
        .insert(board_address, BoardTable { entries, by_color });
    }
    changed
  }

  /// Every entry, by board address, to send again after the boards reset
  pub fn entries(&self) -> Vec<(u8, u8, Rgb)> {
    self
      .boards
      .iter()
      .flat_map(|(board_address, table)| {
        table
          .entries
          .iter()
          .enumerate()
          .map(|(entry, color)| (*board_address, entry as u8, *color))
      })
      .collect()
  }

  /// The entry with `color`, as it's sent, in the table of the board `address` is on
  pub fn entry(&self, address: ExpAddress, color: Rgb) -> Option<u8> {
    let table = self.boards.get(&address.board_address)?;
    table.by_color.get(&color).copied()
  }
}

/// Whether LEDs are set from the EXP boards' color tables. Off sets every LED by its color (RD), as before there were
/// tables, to compare with them or to go without them on hardware they don't work on.
pub static COLOR_TABLES: LazyLock<Config<bool>> = LazyLock::new(|| {
  Config::new(
    "Color Tables",
    "Sends the game's palette colors to the lights in half the bytes. Off sends every color as it is.",
    true,
    Toggle,
  )
  .key("color_tables")
});

/// The entries in a board's color table
const TABLE_SIZE: usize = 256;

/// A board's color table
struct BoardTable {
  /// Each entry's color, as sent
  entries: Vec<Rgb>,
  /// The first entry with each color
  by_color: HashMap<Rgb, u8>,
}

#[cfg(test)]
mod tests {
  use std::sync::LazyLock;
  use std::time::Duration;

  use super::*;
  use crate::machine::vm::VirtualLed;
  use crate::testing::Scenario;

  static HALF_GREEN: LazyLock<ColorCorrection> = LazyLock::new(|| {
    ColorCorrection::new("Test Half Green")
      .gamma(1.0)
      .gains(1.0, 0.5, 1.0)
  });
  static PLAIN: LazyLock<LedDefinition> = LazyLock::new(|| LedDefinition::single("plain").build());
  static CORRECTED: LazyLock<LedDefinition> = LazyLock::new(|| {
    LedDefinition::single("corrected")
      .channel_order(ChannelOrder::GRB)
      .correction(&HALF_GREEN)
      .build()
  });
  static SECOND_PLAIN: LazyLock<LedDefinition> =
    LazyLock::new(|| LedDefinition::single("second_plain").build());
  static CHANNELS: LazyLock<LedDefinition> = LazyLock::new(|| {
    LedDefinition::channels()
      .r(LedDefinition::single("red_insert"))
      .g(LedDefinition::single("green_insert"))
      .build()
  });

  const RED: Rgb = Rgb::new(255, 0, 0);
  const WHITE: Rgb = Rgb::new(255, 255, 255);

  fn board(leds: Vec<&'static LedDefinition>) -> ExpBoard {
    ExpBoard::fp_exp0061(JumperState::Open, JumperState::Open)
      .wire_led_port(1, LedPort::ws2812().leds(leds))
  }

  fn lookup(leds: Vec<&'static LedDefinition>) -> LightLookup {
    LightLookup::new(&Hardware::resolve_expansion_boards(&vec![board(leds)]), &[])
  }

  fn led_of(lights: &LightLookup, name: &'static str) -> LedAddress {
    let name = LedDefinition::child_name(name, 0);
    lights
      .by_name(&name)
      .unwrap()
      .address
      .led()
      .unwrap()
      .clone()
  }

  #[test]
  fn each_color_has_an_entry_for_each_kind_of_rgb_light() {
    let lights = lookup(vec![&PLAIN, &CORRECTED, &SECOND_PLAIN, &CHANNELS]);
    let mut tables = ColorTables::default();
    let sent = tables.use_colors(vec![RED, WHITE], &lights, &ConfigCollection::default());

    // plain then corrected, as their LEDs are on the port. The single-channel lights get none.
    let entries: Vec<(u8, Rgb)> = sent
      .iter()
      .map(|(_, entry, color)| (*entry, *color))
      .collect();
    assert_eq!(
      entries,
      [
        (0, RED),
        (1, WHITE),
        // half green, then green first
        (2, Rgb::new(0, 255, 0)),
        (3, Rgb::new(128, 255, 255)),
      ]
    );
    let address = led_of(&lights, "plain").exp;
    assert_eq!(tables.entry(address, Rgb::new(128, 255, 255)), Some(3));
    assert_eq!(tables.entry(address, Rgb::new(1, 2, 3)), None);
  }

  #[test]
  fn a_color_sent_the_same_way_twice_takes_the_first_entry() {
    let lights = lookup(vec![&PLAIN, &CORRECTED]);
    let mut tables = ColorTables::default();
    tables.use_colors(vec![Rgb::black()], &lights, &ConfigCollection::default());
    assert_eq!(
      tables.entry(led_of(&lights, "plain").exp, Rgb::black()),
      Some(0)
    );
  }

  #[test]
  fn a_board_with_only_single_channel_lights_has_no_table() {
    let lights = lookup(vec![&CHANNELS]);
    let mut tables = ColorTables::default();
    let sent = tables.use_colors(vec![RED], &lights, &ConfigCollection::default());
    assert!(sent.is_empty());
    assert_eq!(tables.entry(led_of(&lights, "red_insert").exp, RED), None);
  }

  #[test]
  fn a_correction_changing_resends_only_the_entries_it_changes() {
    let lights = lookup(vec![&PLAIN, &CORRECTED]);
    let config = ConfigCollection::default();
    let mut tables = ColorTables::default();
    tables.use_colors(vec![RED, WHITE], &lights, &config);
    assert!(tables.refresh(&lights, &config).is_empty());

    config.set(&COLOR_CORRECTION, false);
    let changed: Vec<(u8, Rgb)> = tables
      .refresh(&lights, &config)
      .into_iter()
      .map(|(_, entry, color)| (entry, color))
      .collect();
    // red has no green to halve, so only white changes, and it keeps its entry
    assert_eq!(changed, [(3, Rgb::new(255, 255, 255))]);
  }

  #[test]
  fn with_color_tables_off_no_color_has_an_entry() {
    let lights = lookup(vec![&PLAIN]);
    let config = ConfigCollection::default();
    config.set(&COLOR_TABLES, false);
    let mut tables = ColorTables::default();
    let address = led_of(&lights, "plain").exp;
    assert!(tables.use_colors(vec![RED], &lights, &config).is_empty());
    assert_eq!(tables.entry(address, RED), None);

    // turned on, every entry is sent
    config.set(&COLOR_TABLES, true);
    assert_eq!(
      tables.refresh(&lights, &config),
      [(address.board_address, 0, RED)]
    );
    assert_eq!(tables.entry(address, RED), Some(0));

    // and off again, none is used
    config.set(&COLOR_TABLES, false);
    assert!(tables.refresh(&lights, &config).is_empty());
    assert_eq!(tables.entry(address, RED), None);
  }

  #[test]
  fn colors_past_the_table_are_left_out() {
    let lights = lookup(vec![&PLAIN, &CORRECTED]);
    let colors = (0..200).map(|i| Rgb::new(i as u8, 0, 0)).collect();
    let mut tables = ColorTables::default();
    let sent = tables.use_colors(colors, &lights, &ConfigCollection::default());
    assert_eq!(sent.len(), TABLE_SIZE);
  }

  fn app() -> App {
    App::new(BootConfig {
      exp_network: ExpNetwork::new(vec![board(vec![&PLAIN, &CORRECTED])]),
      config_path: None,
      metrics_path: None,
      content_path: None,
      system_interval: Duration::from_millis(10),
      ..BootConfig::default()
    })
  }

  #[test]
  fn leds_showing_a_table_color_are_set_by_its_entry() {
    let mut s = Scenario::new(app()).start();
    let plain = s.act(|ctx| led_of(&ctx.lights, "plain"));
    let corrected = s.act(|ctx| led_of(&ctx.lights, "corrected"));
    s.act(|ctx| ctx.lights.use_color_table(vec![RED, WHITE]));

    s.act(|ctx| ctx.lights.set(plain.exp, vec![(plain.index, RED)]));
    assert_eq!(
      s.hardware().led(plain.exp, plain.index),
      Some(VirtualLed::Entry(0))
    );
    assert_eq!(s.hardware().led_color(plain.exp, plain.index), Some(RED));

    // corrected and reordered, white is entry 3
    s.act(|ctx| {
      ctx
        .lights
        .set(corrected.exp, vec![(corrected.index, WHITE)])
    });
    assert_eq!(
      s.hardware().led(corrected.exp, corrected.index),
      Some(VirtualLed::Entry(3))
    );

    let other = Rgb::new(1, 2, 3);
    s.act(|ctx| ctx.lights.set(plain.exp, vec![(plain.index, other)]));
    assert_eq!(
      s.hardware().led(plain.exp, plain.index),
      Some(VirtualLed::Color(other))
    );
  }

  #[test]
  fn a_reconnect_fills_the_tables_again() {
    let mut s = Scenario::new(app()).start();
    let plain = s.act(|ctx| led_of(&ctx.lights, "plain"));
    s.act(|ctx| ctx.lights.use_color_table(vec![RED, WHITE]));
    s.disconnect_machine();

    s.reconnect_machine();
    assert_eq!(
      s.hardware().color_table_entry(plain.exp.board_address, 0),
      Some(RED)
    );
    assert_eq!(
      s.hardware().color_table_entry(plain.exp.board_address, 3),
      Some(Rgb::new(128, 255, 255))
    );
  }

  #[test]
  fn a_correction_changing_resends_entries_but_leds_keep_their_color_until_set_again() {
    let mut s = Scenario::new(app()).start();
    let corrected = s.act(|ctx| led_of(&ctx.lights, "corrected"));
    s.act(|ctx| ctx.lights.use_color_table(vec![RED, WHITE]));
    s.act(|ctx| {
      ctx
        .lights
        .set(corrected.exp, vec![(corrected.index, WHITE)])
    });

    s.act(|ctx| ctx.config.set(&COLOR_CORRECTION, false));
    s.emit(ConfigChanged(COLOR_CORRECTION.display().key));
    let board_address = corrected.exp.board_address;
    assert_eq!(
      s.hardware().color_table_entry(board_address, 3),
      Some(WHITE)
    );
    // a board doesn't recolor an LED when its entry changes
    assert_eq!(
      s.hardware().led_color(corrected.exp, corrected.index),
      Some(Rgb::new(128, 255, 255))
    );

    s.act(|ctx| {
      ctx
        .lights
        .set(corrected.exp, vec![(corrected.index, WHITE)])
    });
    assert_eq!(
      s.hardware().led_color(corrected.exp, corrected.index),
      Some(WHITE)
    );
  }
}
