use std::sync::LazyLock;
use std::time::Duration;

use image::Rgb;
use rusb::UsbContext;

use frontbox_core::prelude::{
  Choices, ColorCorrection, ColorCorrectionValues, Config, ConfigDefinition, ConfigDomainValue,
  ConfigType,
};
use frontbox_display::{DeviceOutput, DisplayDevice, DisplaySize};

const VENDOR_ID: u16 = 0x0314;
const PRODUCT_ID: u16 = 0xE457;
/// A frame takes a few milliseconds to send. Longer than this means the device has stalled.
const WRITE_TIMEOUT: Duration = Duration::from_millis(100);
/// Each channel is sent in 6 bits in `Pin2DmdFormat::SixBit`
const MAX_LEVEL: u8 = 63;
/// How often a frame is sent again while dithering changes from frame to frame
const DITHER_REWRITE: Duration = Duration::from_millis(6);

/// The default correction a `Pin2Dmd` takes unless its `DisplayDefinition` is given another
pub static DMD_CORRECTION: LazyLock<ColorCorrection> =
  LazyLock::new(|| ColorCorrection::new("DMD").gamma(2.2));

pub static DMD_FORMAT: LazyLock<Config<Pin2DmdFormat>> = LazyLock::new(|| {
  Config::new(
    "DMD Format",
    "Change color encoding",
    Pin2DmdFormat::SixBit,
    Choices(&FORMAT_NAMES),
  )
  .key("dmd_format")
});

pub static DMD_DITHERING: LazyLock<Config<Pin2DmdDithering>> = LazyLock::new(|| {
  Config::new(
    "DMD Dithering",
    "Shows the levels between 6-bit ones by mixing the two nearest",
    Pin2DmdDithering::Off,
    Choices(&DITHERING_NAMES),
  )
  .key("dmd_dithering")
});

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum PanelType {
  Rgb,
  Rbg,
}

/// A PIN2DMD display connected over USB. It takes [`DMD_CORRECTION`] unless given another, and [`DMD_FORMAT`] and
/// [`DMD_DITHERING`] say how it's sent frames.
pub struct Pin2Dmd {
  handle: Option<rusb::DeviceHandle<rusb::Context>>,
  panel: PanelType,
  size: DisplaySize,
  elements: usize,
  /// Each red, green, and blue value in sixteenths of a 6-bit level, built from `levels_for`
  levels: [[u16; 256]; 3],
  /// Each red, green, and blue value at 8 bits, for the raw format, built from `levels_for`
  bytes: [[u8; 256]; 3],
  levels_for: ColorCorrectionValues,
  /// As of the last write
  dithering: Pin2DmdDithering,
  format: Pin2DmdFormat,
  /// Counts writes, for dithering that changes from frame to frame
  writes: usize,
}

impl Pin2Dmd {
  /// The device is opened once [`DisplaySystem`](frontbox_display::DisplaySystem) spawns
  pub fn new(width: u32, height: u32, panel: PanelType) -> Self {
    let levels_for = ColorCorrectionValues::NONE;
    Self {
      handle: None,
      panel,
      size: DisplaySize::new(width, height),
      elements: width as usize * height as usize / 2,
      levels: levels(&levels_for),
      bytes: bytes(&levels_for),
      levels_for,
      dithering: Pin2DmdDithering::Off,
      format: Pin2DmdFormat::SixBit,
      writes: 0,
    }
  }

  /// `color` as levels in the panel's channel order
  fn ordered<T>(&self, [r, g, b]: [T; 3]) -> [T; 3] {
    match self.panel {
      PanelType::Rgb => [r, g, b],
      PanelType::Rbg => [r, b, g],
    }
  }

  /// The 6-bit level of each channel of the pixel at `index`, row-major from the top left
  fn six_bit(&self, pixels: &[Rgb<u8>], index: usize) -> [u8; 3] {
    let Rgb([r, g, b]) = pixels[index];
    let width = self.size.width as usize;
    let threshold = self
      .dithering
      .threshold(index % width, index / width, self.writes);
    let level = |channel: usize, value: u8| {
      ((self.levels[channel][value as usize] + threshold) >> 4).min(MAX_LEVEL as u16) as u8
    };
    self.ordered([level(0, r), level(1, g), level(2, b)])
  }

  /// Pack a frame into the PIN2DMD's 6-bit format: 6 bitplanes for each channel, each byte carrying a pixel from the
  /// top half and the one at the same place in the bottom half. From MPF's PIN2DMD driver.
  fn pack_six_bit(&self, pixels: &[Rgb<u8>]) -> Vec<u8> {
    let mut buf = vec![0u8; self.elements * 6 + 4];
    buf[0] = 0x81;
    buf[1] = 0xC3;
    buf[2] = 0xE9;
    buf[3] = 18;

    for i in 0..self.elements {
      let [mut pr, mut pg, mut pb] = self.six_bit(pixels, i);
      let [mut prl, mut pgl, mut pbl] = self.six_bit(pixels, self.elements + i);

      // Write 6 bitplanes, LSB first, interleaving top and bottom half
      let mut target_idx = i + 4;
      for _ in 0..6 {
        buf[target_idx] = ((pgl & 1) << 5)
          | ((pbl & 1) << 4)
          | ((prl & 1) << 3)
          | ((pg & 1) << 2)
          | ((pb & 1) << 1)
          | (pr & 1);

        pr >>= 1;
        pg >>= 1;
        pb >>= 1;
        prl >>= 1;
        pgl >>= 1;
        pbl >>= 1;

        target_idx += self.elements;
      }
    }

    buf
  }

  /// Pack a frame into the PIN2DMD's raw format: 8 bits a channel, row-major, after a header giving its length in
  /// 512-byte chunks. From libdmdutil's PIN2DMD driver.
  fn pack_raw(&self, pixels: &[Rgb<u8>]) -> Vec<u8> {
    let length = pixels.len() * 3;
    let mut buf = Vec::with_capacity(length + 4);
    buf.extend([0x52, 0x80, 0x20, (length / 512) as u8]);
    for Rgb([r, g, b]) in pixels {
      buf.extend(self.ordered([
        self.bytes[0][*r as usize],
        self.bytes[1][*g as usize],
        self.bytes[2][*b as usize],
      ]));
    }
    buf
  }

  /// Takes up the correction and settings a frame is sent with
  fn follow(&mut self, output: &DeviceOutput) {
    if output.correction != self.levels_for {
      self.levels = levels(&output.correction);
      self.bytes = bytes(&output.correction);
      self.levels_for = output.correction;
    }
    let setting = |index: usize| output.settings.get(index).copied();
    self.format = setting(0).map_or(Pin2DmdFormat::SixBit, Pin2DmdFormat::from_value);
    self.dithering = setting(1).map_or(Pin2DmdDithering::Off, Pin2DmdDithering::from_value);
  }
}

impl DisplayDevice for Pin2Dmd {
  fn size(&self) -> DisplaySize {
    self.size
  }

  fn correction(&self) -> Option<ColorCorrection> {
    Some(DMD_CORRECTION.clone())
  }

  fn configs(&self) -> Vec<ConfigDefinition> {
    vec![
      DMD_FORMAT.display().clone(),
      DMD_DITHERING.display().clone(),
    ]
  }

  fn open(&mut self) -> Result<(), String> {
    self.handle = None;
    let context = rusb::Context::new().map_err(|e| e.to_string())?;
    let device = context
      .devices()
      .map_err(|e| format!("couldn't list USB devices: {}", e))?
      .iter()
      .find(|device| {
        device
          .device_descriptor()
          .is_ok_and(|desc| desc.vendor_id() == VENDOR_ID && desc.product_id() == PRODUCT_ID)
      })
      .ok_or("no PIN2DMD connected")?;

    let handle = device.open().map_err(|e| e.to_string())?;
    handle.claim_interface(0).map_err(|e| e.to_string())?;
    self.handle = Some(handle);
    Ok(())
  }

  fn write(&mut self, frame: &[Rgb<u8>], output: &DeviceOutput) -> Result<(), String> {
    let expected = self.size.width as usize * self.size.height as usize;
    if frame.len() != expected {
      return Err(format!(
        "a frame of {} pixels, where the display has {}",
        frame.len(),
        expected
      ));
    }
    self.follow(output);
    self.writes = self.writes.wrapping_add(1);
    let buf = match self.format {
      Pin2DmdFormat::SixBit => self.pack_six_bit(frame),
      Pin2DmdFormat::Raw => self.pack_raw(frame),
    };
    let handle = self.handle.as_ref().ok_or("not open")?;
    handle
      .write_bulk(0x01, &buf, WRITE_TIMEOUT)
      .map_err(|e| e.to_string())?;
    Ok(())
  }

  fn rewrite_after(&self) -> Option<Duration> {
    (self.format == Pin2DmdFormat::SixBit && self.dithering.changes_each_frame())
      .then_some(DITHER_REWRITE)
  }
}

/// How frames are sent to a PIN2DMD. See [`DMD_FORMAT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin2DmdFormat {
  SixBit,
  Raw,
}

const FORMAT_NAMES: [&str; 2] = ["6-bit", "Raw"];

impl ConfigType for Pin2DmdFormat {
  fn to_value(&self) -> ConfigDomainValue {
    ConfigDomainValue::Choice(*self as usize)
  }

  fn from_value(value: ConfigDomainValue) -> Self {
    match value {
      ConfigDomainValue::Choice(1) => Self::Raw,
      _ => Self::SixBit,
    }
  }

  fn display(&self) -> String {
    FORMAT_NAMES[*self as usize].to_string()
  }
}

/// How a PIN2DMD shows levels between its 6-bit ones. See [`DMD_DITHERING`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin2DmdDithering {
  Off,
  /// Neighboring pixels round differently, in a fixed 4 x 4 pattern
  Pattern,
  /// Every pixel rounds differently from frame to frame, over 4 frames
  Frames,
  /// The pattern, moved each frame
  PatternAndFrames,
}

const DITHERING_NAMES: [&str; 4] = ["Off", "Pattern", "Frames", "Pattern and frames"];

/// The order a 4 x 4 pattern's pixels round up in, so each step up adds one spread out from the others (Bayer)
const PATTERN: [[u16; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
/// The same over 4 frames
const FRAMES: [u16; 4] = [0, 8, 4, 12];

impl Pin2DmdDithering {
  /// What's added to a level in sixteenths before it's rounded down, at pixel (`x`, `y`) on the `write`th frame
  fn threshold(self, x: usize, y: usize, write: usize) -> u16 {
    let pattern = PATTERN[y % 4][x % 4];
    let frame = FRAMES[write % 4];
    match self {
      Self::Off => 8,
      Self::Pattern => pattern,
      Self::Frames => frame + 2,
      Self::PatternAndFrames => (pattern + frame) % 16,
    }
  }

  fn changes_each_frame(self) -> bool {
    matches!(self, Self::Frames | Self::PatternAndFrames)
  }
}

impl ConfigType for Pin2DmdDithering {
  fn to_value(&self) -> ConfigDomainValue {
    ConfigDomainValue::Choice(*self as usize)
  }

  fn from_value(value: ConfigDomainValue) -> Self {
    match value {
      ConfigDomainValue::Choice(1) => Self::Pattern,
      ConfigDomainValue::Choice(2) => Self::Frames,
      ConfigDomainValue::Choice(3) => Self::PatternAndFrames,
      _ => Self::Off,
    }
  }

  fn display(&self) -> String {
    DITHERING_NAMES[*self as usize].to_string()
  }
}

/// Every red, green, and blue value under `correction`, in sixteenths of a 6-bit level
fn levels(correction: &ColorCorrectionValues) -> [[u16; 256]; 3] {
  let mut levels = [[0; 256]; 3];
  for (channel, table) in levels.iter_mut().enumerate() {
    for (value, level) in table.iter_mut().enumerate() {
      *level = (correction.channel(channel, value as u8).clamp(0.0, 1.0)
        * (MAX_LEVEL as f32 * 16.0))
        .round() as u16;
    }
  }
  levels
}

/// Every red, green, and blue value under `correction`, at 8 bits
fn bytes(correction: &ColorCorrectionValues) -> [[u8; 256]; 3] {
  let mut bytes = [[0; 256]; 3];
  for (channel, table) in bytes.iter_mut().enumerate() {
    for (value, byte) in table.iter_mut().enumerate() {
      *byte = correction.channel_to(channel, value as u8, u8::MAX);
    }
  }
  bytes
}

#[cfg(test)]
mod tests {
  use super::*;

  fn display(dithering: Pin2DmdDithering, correction: ColorCorrectionValues) -> Pin2Dmd {
    let mut dmd = Pin2Dmd::new(4, 4, PanelType::Rgb);
    dmd.follow(&DeviceOutput {
      correction,
      settings: vec![Pin2DmdFormat::SixBit.to_value(), dithering.to_value()],
    });
    dmd
  }

  /// The red level of each pixel of a 4 x 4 frame of one color
  fn reds(dmd: &Pin2Dmd, red: u8) -> Vec<u8> {
    let frame = vec![Rgb([red, 0, 0]); 16];
    (0..16).map(|index| dmd.six_bit(&frame, index)[0]).collect()
  }

  #[test]
  fn without_dithering_levels_round_to_the_nearest() {
    let dmd = display(Pin2DmdDithering::Off, ColorCorrectionValues::NONE);
    assert_eq!(reds(&dmd, 0), vec![0; 16]);
    assert_eq!(reds(&dmd, 255), vec![63; 16]);
    // 128 is 31.6 of 63
    assert_eq!(reds(&dmd, 128), vec![32; 16]);
  }

  #[test]
  fn a_pattern_mixes_the_two_nearest_levels_in_proportion() {
    let dmd = display(Pin2DmdDithering::Pattern, ColorCorrectionValues::NONE);
    // 128 is 31.6 of 63, so about 10 of 16 pixels go up to 32
    let levels = reds(&dmd, 128);
    assert!(levels.iter().all(|level| *level == 31 || *level == 32));
    assert_eq!(levels.iter().filter(|level| **level == 32).count(), 10);
    assert_eq!(reds(&dmd, 255), vec![63; 16]);
    assert_eq!(reds(&dmd, 0), vec![0; 16]);
  }

  #[test]
  fn frames_change_only_while_dithering_changes_each_frame() {
    let mut dmd = display(Pin2DmdDithering::Frames, ColorCorrectionValues::NONE);
    assert!(dmd.rewrite_after().is_some());
    let first = reds(&dmd, 128);
    dmd.writes += 1;
    assert_ne!(first, reds(&dmd, 128));

    let dmd = display(Pin2DmdDithering::Pattern, ColorCorrectionValues::NONE);
    assert!(dmd.rewrite_after().is_none());
  }

  #[test]
  fn a_gain_lowers_its_channel_only() {
    let dmd = display(
      Pin2DmdDithering::Off,
      ColorCorrectionValues {
        gains: [1.0, 0.5, 1.0],
        ..ColorCorrectionValues::NONE
      },
    );
    let frame = vec![Rgb([255, 255, 255]); 16];
    assert_eq!(dmd.six_bit(&frame, 0), [63, 32, 63]);
  }

  #[test]
  fn raw_frames_are_8_bits_a_channel_after_a_header() {
    let mut dmd = Pin2Dmd::new(128, 32, PanelType::Rbg);
    dmd.follow(&DeviceOutput::default());
    let frame = vec![Rgb([1, 2, 3]); 128 * 32];
    let buf = dmd.pack_raw(&frame);
    assert_eq!(buf[..4], [0x52, 0x80, 0x20, 24]);
    assert_eq!(buf.len(), 4 + 128 * 32 * 3);
    // the panel takes blue before green
    assert_eq!(buf[4..7], [1, 3, 2]);
  }
}
