use std::sync::LazyLock;
use std::time::Duration;

use image::Rgb;
use rusb::UsbContext;

use frontbox_core::prelude::{ColorCorrection, ColorCorrectionValues};
use frontbox_display::{DisplayDevice, DisplaySize};

const VENDOR_ID: u16 = 0x0314;
const PRODUCT_ID: u16 = 0xE457;
/// A frame takes a few milliseconds to send. Longer than this means the device has stalled.
const WRITE_TIMEOUT: Duration = Duration::from_millis(100);
/// Each channel is sent in 6 bits
const MAX_LEVEL: u8 = 63;

/// The correction a `Pin2Dmd` takes unless its `DisplayDefinition` is given another
pub static DMD_CORRECTION: LazyLock<ColorCorrection> =
  LazyLock::new(|| ColorCorrection::new("DMD"));

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum PanelType {
  Rgb,
  Rbg,
}

/// A PIN2DMD display connected over USB. It takes [`DMD_CORRECTION`] unless given another.
pub struct Pin2Dmd {
  handle: Option<rusb::DeviceHandle<rusb::Context>>,
  panel: PanelType,
  size: DisplaySize,
  elements: usize,
  /// The level each red, green, and blue value is sent at, built from `levels_for`
  levels: [[u8; 256]; 3],
  levels_for: ColorCorrectionValues,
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
      levels_for,
    }
  }

  /// Pack a frame into the PIN2DMD wire format
  fn pack(&self, pixels: &[Rgb<u8>]) -> Vec<u8> {
    let mut buf = vec![0u8; self.elements * 6 + 4];
    buf[0] = 0x81;
    buf[1] = 0xC3;
    buf[2] = 0xE9;
    buf[3] = 18;

    let level = |Rgb([r, g, b]): Rgb<u8>| {
      let [r, g, b] = [
        self.levels[0][r as usize],
        self.levels[1][g as usize],
        self.levels[2][b as usize],
      ];
      // Select channel order based on panel type, matching MPF rgb/rbg logic
      match self.panel {
        PanelType::Rgb => (r, g, b),
        PanelType::Rbg => (r, b, g),
      }
    };

    for i in 0..self.elements {
      // each element carries a pixel from the top half and the one at the same place in the bottom half
      let (mut pr, mut pg, mut pb) = level(pixels[i]);
      let (mut prl, mut pgl, mut pbl) = level(pixels[self.elements + i]);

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
}

impl DisplayDevice for Pin2Dmd {
  fn size(&self) -> DisplaySize {
    self.size
  }

  fn correction(&self) -> Option<ColorCorrection> {
    Some(DMD_CORRECTION.clone())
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

  fn write(&mut self, frame: &[Rgb<u8>], correction: &ColorCorrectionValues) -> Result<(), String> {
    let expected = self.size.width as usize * self.size.height as usize;
    if frame.len() != expected {
      return Err(format!(
        "a frame of {} pixels, where the display has {}",
        frame.len(),
        expected
      ));
    }
    if *correction != self.levels_for {
      self.levels = levels(correction);
      self.levels_for = *correction;
    }
    let buf = self.pack(frame);
    let handle = self.handle.as_ref().ok_or("not open")?;
    handle
      .write_bulk(0x01, &buf, WRITE_TIMEOUT)
      .map_err(|e| e.to_string())?;
    Ok(())
  }
}

/// The 6-bit level of every red, green, and blue value under `correction`
fn levels(correction: &ColorCorrectionValues) -> [[u8; 256]; 3] {
  let mut levels = [[0; 256]; 3];
  for (channel, table) in levels.iter_mut().enumerate() {
    for (value, level) in table.iter_mut().enumerate() {
      *level = correction.channel_to(channel, value as u8, MAX_LEVEL);
    }
  }
  levels
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn levels_span_six_bits() {
    let levels = levels(&ColorCorrectionValues {
      gamma: 2.2,
      ..ColorCorrectionValues::NONE
    });
    for table in levels {
      assert_eq!(table[0], 0);
      assert_eq!(table[255], MAX_LEVEL);
      assert!(table.windows(2).all(|pair| pair[0] <= pair[1]));
    }
  }

  #[test]
  fn a_gain_lowers_its_channel_only() {
    let levels = levels(&ColorCorrectionValues {
      gains: [1.0, 0.5, 1.0],
      ..ColorCorrectionValues::NONE
    });
    assert_eq!(levels[0][255], 63);
    assert_eq!(levels[1][255], 32);
    assert_eq!(levels[2][255], 63);
  }
}
