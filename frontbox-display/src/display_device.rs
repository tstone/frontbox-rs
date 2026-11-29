use std::time::Duration;

use frontbox_core::prelude::{
  ColorCorrection, ColorCorrectionValues, ConfigDefinition, ConfigDomainValue,
};
use image::Rgb;

/// A display that frames can be written to, such as `frontbox-dmd`'s `Pin2Dmd`. Its methods are called from a thread
/// of its own, so they can block, except [`correction`](Self::correction) and [`configs`](Self::configs), which are
/// read once when its [`DisplayDefinition`](crate::DisplayDefinition) is made.
pub trait DisplayDevice: Send + 'static {
  /// The display's size in pixels. Every frame written has exactly this many.
  fn size(&self) -> DisplaySize;

  /// The correction it takes unless its [`DisplayDefinition`](crate::DisplayDefinition) is given one. `None`, the
  /// default, for a display that shows sRGB as it is, such as a monitor.
  fn correction(&self) -> Option<ColorCorrection> {
    None
  }

  /// Operator configs for how it sends frames. Their values come with each frame, in
  /// [`DeviceOutput::settings`], in this order, and a change sends the frame again.
  fn configs(&self) -> Vec<ConfigDefinition> {
    Vec::new()
  }

  /// Find and open the device. Called again after a failure, so it should replace anything already open.
  fn open(&mut self) -> Result<(), String>;

  /// Write a frame, row-major from the top left, as `output` says. An error means the device is lost, and it's opened
  /// again.
  fn write(&mut self, frame: &[Rgb<u8>], output: &DeviceOutput) -> Result<(), String>;

  /// How long after a write to write the same frame again, for a device that sends it differently each time (such as
  /// dithering that changes from frame to frame). `None`, the default, writes a frame once. Asked after each write.
  fn rewrite_after(&self) -> Option<Duration> {
    None
  }
}

/// How a device sends a frame
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceOutput {
  /// The display's correction. [`ColorCorrectionValues::NONE`] for a display with none.
  pub correction: ColorCorrectionValues,
  /// The values of [`DisplayDevice::configs`], in the same order
  pub settings: Vec<ConfigDomainValue>,
}

impl Default for DeviceOutput {
  fn default() -> Self {
    Self {
      correction: ColorCorrectionValues::NONE,
      settings: Vec::new(),
    }
  }
}

/// Something besides the device that shows a display's frames, such as the console. It's given each frame that differs
/// from the last, on the run loop, so it should only keep the frame and leave the work of showing it to another thread.
pub trait DisplayMirror: 'static {
  /// Called once when the [`DisplaySystem`](crate::DisplaySystem) spawns, with the display's name and size
  fn attach(&mut self, display: &str, size: DisplaySize);

  /// A frame of the size given to `attach`, row-major from the top left
  fn show(&mut self, frame: &[Rgb<u8>]);
}

/// A display's size in pixels
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct DisplaySize {
  pub width: u32,
  pub height: u32,
}

impl DisplaySize {
  pub fn new(width: u32, height: u32) -> Self {
    Self { width, height }
  }

  /// How many pixels a frame has
  pub fn pixels(&self) -> usize {
    self.width as usize * self.height as usize
  }
}
