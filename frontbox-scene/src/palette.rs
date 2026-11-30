//! Palettes: the colors a game's scenes are drawn from, each a `.hex` file

use std::sync::Arc;

use frontbox_core::prelude::*;

/// The game's palette, at the root of its content folder. A game without one has no palette, and the editor offers the
/// named colors.
pub const GAME_PALETTE: &str = "palette.hex";

/// Palettes, each as its colors in the file's order. A palette's file has one color per line as `rrggbb`, which is how
/// Lospec offers its palettes as `.hex` downloads:
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # use frontbox_scene::*;
/// let colors = Palettes::load("palette.hex", b"000000\nf0edd8\n".to_vec()).unwrap();
/// assert_eq!(&colors[..], &[[0, 0, 0], [240, 237, 216]]);
/// ```
pub struct Palettes;

impl Resource for Palettes {
  type Item = Arc<[[u8; 3]]>;
  const NAME: &'static str = "palette";
  const EXTENSIONS: &'static [&'static str] = &["hex"];

  /// Empty lines are skipped, and a `#` before a color is allowed
  fn load(_name: &str, bytes: Vec<u8>) -> Result<Self::Item, String> {
    let text = String::from_utf8(bytes).map_err(|_| "it isn't text".to_string())?;
    let mut colors = Vec::new();
    for (index, line) in text.lines().enumerate() {
      let line = line.trim();
      if line.is_empty() {
        continue;
      }
      let color = parse_color(line)
        .ok_or_else(|| format!("line {} isn't a color as rrggbb: \"{line}\"", index + 1))?;
      colors.push(color);
    }
    match colors.is_empty() {
      true => Err("it has no colors".into()),
      false => Ok(colors.into()),
    }
  }

  fn size(colors: &Self::Item) -> u64 {
    (colors.len() * 3) as u64
  }
}

/// A palette's file: one `rrggbb` line per color
pub fn palette_file(colors: &[[u8; 3]]) -> String {
  colors
    .iter()
    .map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}\n"))
    .collect()
}

fn parse_color(line: &str) -> Option<[u8; 3]> {
  let hex = line.strip_prefix('#').unwrap_or(line);
  if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
    return None;
  }
  let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
  Some([channel(0)?, channel(2)?, channel(4)?])
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn it_reads_a_lospec_file() {
    let colors = Palettes::load("a.hex", b"000000\r\n00021c\r\n#F0EDD8\r\n\r\n".to_vec()).unwrap();
    assert_eq!(&colors[..], &[[0, 0, 0], [0, 2, 28], [240, 237, 216]]);
  }

  #[test]
  fn it_names_the_line_that_isnt_a_color() {
    let error = Palettes::load("a.hex", b"000000\nblue\n".to_vec()).unwrap_err();
    assert!(error.contains("line 2"), "{error}");
  }

  #[test]
  fn it_needs_a_color() {
    assert!(Palettes::load("a.hex", b"\n\n".to_vec()).is_err());
  }

  #[test]
  fn its_file_reads_back() {
    let colors = [[0, 2, 28], [255, 128, 7]];
    assert_eq!(palette_file(&colors), "00021c\nff8007\n");
    let read = Palettes::load("a.hex", palette_file(&colors).into_bytes()).unwrap();
    assert_eq!(&read[..], &colors);
  }
}
