//! Palettes: the colors a game's scenes are drawn from, each a `.hex` file

use std::sync::Arc;

use frontbox_core::prelude::*;

/// The game's palette, at the root of its content folder. frontbox-display's bundle adds frontbox's own by this name, which
/// a game's own file replaces. An app with neither has no palette, and the editor offers the named colors.
pub const GAME_PALETTE: &str = "palette.hex";

/// A palette: its colors in the file's order, and who made it
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Palette {
  pub colors: Vec<[u8; 3]>,
  /// Its name where it's from, such as on Lospec
  pub name: Option<String>,
  pub author: Option<String>,
}

impl Palette {
  /// The palette in a `.hex` file's text. See [`Palettes`].
  pub fn parse(text: &str) -> Result<Self, String> {
    let mut palette = Self::default();
    for (index, line) in text.lines().enumerate() {
      let line = line.trim();
      if line.is_empty() {
        continue;
      }
      if let Some(comment) = line.strip_prefix(';') {
        match comment.trim().split_once(':') {
          Some(("name", value)) => palette.name = Some(value.trim().to_string()),
          Some(("author", value)) => palette.author = Some(value.trim().to_string()),
          _ => {}
        }
        continue;
      }
      let color = parse_color(line)
        .ok_or_else(|| format!("line {} isn't a color as rrggbb: \"{line}\"", index + 1))?;
      palette.colors.push(color);
    }
    match palette.colors.is_empty() {
      true => Err("it has no colors".into()),
      false => Ok(palette),
    }
  }

  /// The palette's `.hex` file: its name and author, if it has them, then one `rrggbb` line per color
  pub fn file(&self) -> String {
    let about = [("name", &self.name), ("author", &self.author)]
      .into_iter()
      .filter_map(|(key, value)| Some(format!("; {key}: {}\n", value.as_deref()?)));
    let colors = self
      .colors
      .iter()
      .map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}\n"));
    about.chain(colors).collect()
  }
}

/// Palettes, by their file in the content folder. A palette's file has one color per line as `rrggbb`, which is how
/// Lospec offers its palettes as `.hex` downloads. Comment lines start with `;`, and two at the top can say where it's
/// from, which Lospec's files leave out:
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # use frontbox_scene::*;
/// let file = "; name: Jehkoba32\n; author: Jehkoba\n000000\nf0edd8\n";
/// let palette = Palettes::load("palette.hex", file.into()).unwrap();
/// assert_eq!(palette.colors, [[0, 0, 0], [240, 237, 216]]);
/// assert_eq!(palette.author.as_deref(), Some("Jehkoba"));
/// ```
pub struct Palettes;

impl Resource for Palettes {
  type Item = Arc<Palette>;
  const NAME: &'static str = "palette";
  const EXTENSIONS: &'static [&'static str] = &["hex"];

  /// Empty lines are skipped, and a `#` before a color is allowed
  fn load(_name: &str, bytes: Vec<u8>) -> Result<Self::Item, String> {
    let text = String::from_utf8(bytes).map_err(|_| "it isn't text".to_string())?;
    Palette::parse(&text).map(Arc::new)
  }

  fn size(palette: &Self::Item) -> u64 {
    (palette.colors.len() * 3) as u64
  }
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
    let palette = Palette::parse("000000\r\n00021c\r\n#F0EDD8\r\n\r\n").unwrap();
    assert_eq!(palette.colors, [[0, 0, 0], [0, 2, 28], [240, 237, 216]]);
    assert_eq!(palette.name, None);
  }

  #[test]
  fn it_reads_who_made_it() {
    let palette =
      Palette::parse("; name: 🌟calm 48🌟\n; author: Durk\n; anything else\nc93426\n").unwrap();
    assert_eq!(palette.name.as_deref(), Some("🌟calm 48🌟"));
    assert_eq!(palette.author.as_deref(), Some("Durk"));
    assert_eq!(palette.colors, [[0xc9, 0x34, 0x26]]);
  }

  #[test]
  fn it_names_the_line_that_isnt_a_color() {
    let error = Palette::parse("000000\nblue\n").unwrap_err();
    assert!(error.contains("line 2"), "{error}");
  }

  #[test]
  fn it_needs_a_color() {
    assert!(Palette::parse("; name: Empty\n\n").is_err());
  }

  #[test]
  fn its_file_reads_back() {
    let palette = Palette {
      colors: vec![[0, 2, 28], [255, 128, 7]],
      name: Some("Two".into()),
      author: None,
    };
    assert_eq!(palette.file(), "; name: Two\n00021c\nff8007\n");
    assert_eq!(Palette::parse(&palette.file()).unwrap(), palette);
  }
}
