//! Forcing the game's palette onto the machine: each color sent is changed to the nearest color on the palette

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use frontbox_core::prelude::*;

use crate::{GAME_PALETTE, Palette, Palettes};

/// Which outputs show only colors on the game's palette ([`GAME_PALETTE`]), to see how a game looks on a palette without
/// changing its scenes. Each color sent is changed to the palette's nearest, before the output's correction.
pub static FORCE_PALETTE: LazyLock<Config<ForcePalette>> = LazyLock::new(|| {
  Config::new(
    "Force Palette",
    "Shows every color as the nearest one on the game's palette (palette.hex), to see how the game looks on it. Off shows colors as they are.",
    ForcePalette::Off,
    Choices(&FORCE_PALETTE_NAMES),
  )
  .key("force_palette")
});

/// Forces `palette` in place of the game's, or the game's again with `None`, without changing any file. The console's
/// Palette tab uses it for the palette being looked at. Outputs take it up as they're next drawn.
pub fn try_palette(palette: Option<Arc<Palette>>) {
  *TRIED.lock().unwrap() = palette;
  TRIED_CHANGES.fetch_add(1, Ordering::Relaxed);
}

/// The outputs the game's palette is forced on. See [`FORCE_PALETTE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForcePalette {
  Off,
  Displays,
  Lights,
  Both,
}

const FORCE_PALETTE_NAMES: [&str; 4] = ["Off", "Displays", "Lights", "Both"];

impl ForcePalette {
  pub fn displays(self) -> bool {
    matches!(self, Self::Displays | Self::Both)
  }

  /// The RGB LEDs. Driver lights and single-channel LEDs show a brightness, so they're left as they are.
  pub fn lights(self) -> bool {
    matches!(self, Self::Lights | Self::Both)
  }
}

impl ConfigType for ForcePalette {
  fn to_value(&self) -> ConfigDomainValue {
    ConfigDomainValue::Choice(*self as usize)
  }

  fn from_value(value: ConfigDomainValue) -> Self {
    match value {
      ConfigDomainValue::Choice(1) => Self::Displays,
      ConfigDomainValue::Choice(2) => Self::Lights,
      ConfigDomainValue::Choice(3) => Self::Both,
      _ => Self::Off,
    }
  }

  fn display(&self) -> String {
    FORCE_PALETTE_NAMES[*self as usize].to_string()
  }
}

/// The game's palette for an output while [`FORCE_PALETTE`] forces it there. Its file is read again at most once a
/// second, so a palette changed on the machine shows soon after.
#[derive(Default)]
pub struct ForcedPalette {
  snap: Option<PaletteSnap>,
  /// When the file was last read. `None` while it isn't forced.
  read_at: Option<Instant>,
  /// Why the file didn't read last time, so it's logged once rather than every second
  failure: Option<String>,
  /// `TRIED_CHANGES` when it was last read, so a palette being tried shows at once
  tried_changes: u64,
}

impl ForcedPalette {
  pub fn new() -> Self {
    Self::default()
  }

  /// Takes up the game's palette while `on`, and lets go of it otherwise. True when colors are now snapped
  /// differently, so whatever was sent before is to be sent again.
  pub fn refresh(&mut self, on: bool, resources: &Resources) -> bool {
    if !on {
      self.read_at = None;
      self.failure = None;
      return self.snap.take().is_some();
    }
    let tried_changes = TRIED_CHANGES.load(Ordering::Relaxed);
    if self.tried_changes == tried_changes
      && self.read_at.is_some_and(|at| at.elapsed() < READ_EVERY)
    {
      return false;
    }
    self.read_at = Some(Instant::now());
    self.tried_changes = tried_changes;
    let tried = TRIED.lock().unwrap().clone();
    let palette = match tried.map_or_else(|| resources.get::<Palettes>(GAME_PALETTE), Ok) {
      Ok(palette) => {
        self.failure = None;
        Some(palette)
      }
      Err(error) => {
        let failure = error.to_string();
        if self.failure.as_ref() != Some(&failure) {
          log::warn!(target: "frontbox::palette", "🎨 The palette can't be forced, as the game's doesn't read: {failure}");
          self.failure = Some(failure);
        }
        None
      }
    };
    match (palette, &self.snap) {
      (Some(palette), Some(snap)) if *palette == **snap.palette() => false,
      (None, None) => false,
      (palette, _) => {
        self.snap = palette.map(PaletteSnap::new);
        true
      }
    }
  }

  /// What colors are snapped with now. `None` while it isn't forced, or the game has no palette.
  pub fn snap(&mut self) -> Option<&mut PaletteSnap> {
    self.snap.as_mut()
  }
}

/// Changes any color to the nearest on a palette, by distance in OKLab, where distance matches how different colors look.
/// Each color's nearest is found the first time it's asked for and kept, so after that it's a lookup.
pub struct PaletteSnap {
  palette: Arc<Palette>,
  /// The palette's colors, after black and white if it doesn't have them, so lights and pixels can still be off or
  /// full white
  colors: Vec<[u8; 3]>,
  oklab: Vec<[f32; 3]>,
  /// One for each 24-bit color: 0 until its nearest is found, then that entry's index plus 1. Colors nearest an entry
  /// past the 255th aren't kept.
  nearest: Vec<u8>,
}

impl PaletteSnap {
  pub fn new(palette: Arc<Palette>) -> Self {
    let missing = [BLACK, WHITE]
      .into_iter()
      .filter(|color| !palette.colors.is_empty() && !palette.colors.contains(color));
    let colors: Vec<[u8; 3]> = missing.chain(palette.colors.iter().copied()).collect();
    let oklab = colors.iter().copied().map(oklab).collect();
    Self {
      palette,
      colors,
      oklab,
      // zeroed, so the OS only gives it memory for the parts that are written
      nearest: vec![0; 1 << 24],
    }
  }

  pub fn palette(&self) -> &Arc<Palette> {
    &self.palette
  }

  /// The palette's color nearest `color`, or black or white. A color on the palette is itself.
  pub fn snap(&mut self, color: [u8; 3]) -> [u8; 3] {
    if self.oklab.is_empty() {
      return color;
    }
    let [r, g, b] = color.map(usize::from);
    let key = r << 16 | g << 8 | b;
    let index = match self.nearest[key] {
      0 => {
        let index = self.nearest_index(color);
        if let Ok(kept) = u8::try_from(index + 1) {
          self.nearest[key] = kept;
        }
        index
      }
      kept => kept as usize - 1,
    };
    self.colors[index]
  }

  fn nearest_index(&self, color: [u8; 3]) -> usize {
    let [l, a, b] = oklab(color);
    let distance = |[el, ea, eb]: &[f32; 3]| (l - el).powi(2) + (a - ea).powi(2) + (b - eb).powi(2);
    self
      .oklab
      .iter()
      .map(distance)
      .enumerate()
      .min_by(|(_, x), (_, y)| x.total_cmp(y))
      .map_or(0, |(index, _)| index)
  }
}

const READ_EVERY: Duration = Duration::from_secs(1);

/// The palette forced in place of the game's. See [`try_palette`].
static TRIED: Mutex<Option<Arc<Palette>>> = Mutex::new(None);
/// Counts each [`try_palette`]
static TRIED_CHANGES: AtomicU64 = AtomicU64::new(0);

const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];

/// An sRGB color in OKLab (Björn Ottosson's), whose distances match how different colors look
fn oklab(color: [u8; 3]) -> [f32; 3] {
  let [r, g, b] = color.map(|channel| {
    let value = channel as f32 / 255.0;
    if value <= 0.04045 {
      value / 12.92
    } else {
      ((value + 0.055) / 1.055).powf(2.4)
    }
  });
  let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
  let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
  let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
  [
    0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
    1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
    0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
  ]
}

#[cfg(test)]
mod tests {
  use super::*;

  fn snap(colors: &[[u8; 3]]) -> PaletteSnap {
    PaletteSnap::new(Arc::new(Palette {
      colors: colors.to_vec(),
      ..Palette::default()
    }))
  }

  #[test]
  fn a_color_on_the_palette_is_itself() {
    let mut snap = snap(&[[0, 0, 0], [200, 30, 40], [255, 255, 255]]);
    assert_eq!(snap.snap([200, 30, 40]), [200, 30, 40]);
    assert_eq!(snap.snap([0, 0, 0]), [0, 0, 0]);
  }

  #[test]
  fn a_color_off_it_goes_to_the_nearest() {
    let mut snap = snap(&[[0, 0, 0], [220, 20, 20], [20, 20, 220], [255, 255, 255]]);
    assert_eq!(snap.snap([180, 40, 60]), [220, 20, 20]);
    assert_eq!(snap.snap([30, 30, 50]), [0, 0, 0]);
    assert_eq!(snap.snap([240, 240, 230]), [255, 255, 255]);
    // and again, from what was kept
    assert_eq!(snap.snap([180, 40, 60]), [220, 20, 20]);
  }

  #[test]
  fn entries_past_the_255th_are_found_each_time() {
    let mut colors: Vec<[u8; 3]> = (0..=255).map(|gray| [gray, gray, gray]).collect();
    colors.push([255, 0, 0]);
    let mut snap = snap(&colors);
    assert_eq!(snap.snap([250, 5, 5]), [255, 0, 0]);
    assert_eq!(snap.snap([250, 5, 5]), [255, 0, 0]);
  }

  #[test]
  fn black_and_white_are_kept_when_the_palette_has_neither() {
    let mut snap = snap(&[[30, 20, 40], [220, 20, 20], [240, 237, 216]]);
    assert_eq!(snap.snap([0, 0, 0]), [0, 0, 0]);
    assert_eq!(snap.snap([255, 255, 255]), [255, 255, 255]);
    assert_eq!(snap.snap([238, 236, 214]), [240, 237, 216]);
    assert_eq!(snap.snap([28, 20, 38]), [30, 20, 40]);
    assert_eq!(snap.snap([200, 30, 30]), [220, 20, 20]);
  }

  #[test]
  fn an_empty_palette_changes_nothing() {
    assert_eq!(snap(&[]).snap([1, 2, 3]), [1, 2, 3]);
  }

  #[test]
  fn it_follows_the_game_palette_file() {
    let mut resources = Resources::without_folder();
    let mut forced = ForcedPalette::new();
    assert!(!forced.refresh(true, &resources));
    assert!(forced.snap().is_none());

    let palette = Palette::parse("ff0000\n0000ff\n").unwrap();
    resources.add::<Palettes>(GAME_PALETTE, Arc::new(palette));
    forced.read_at = None;
    assert!(forced.refresh(true, &resources));
    assert_eq!(forced.snap().unwrap().snap([200, 0, 10]), [255, 0, 0]);
    forced.read_at = None;
    assert!(!forced.refresh(true, &resources), "the same palette");

    try_palette(Some(Arc::new(Palette::parse("00ff00\n").unwrap())));
    assert!(forced.refresh(true, &resources), "one being tried, at once");
    assert_eq!(forced.snap().unwrap().snap([10, 200, 10]), [0, 255, 0]);
    try_palette(None);
    assert!(forced.refresh(true, &resources), "the game's again");
    assert_eq!(forced.snap().unwrap().snap([200, 0, 10]), [255, 0, 0]);

    assert!(forced.refresh(false, &resources));
    assert!(forced.snap().is_none());
  }
}
