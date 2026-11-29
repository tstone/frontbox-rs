use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::scene::{Font, TextOutline};

/// Where each line of a [`ShapeNode::Text`] sits across its box
///
/// [`ShapeNode::Text`]: crate::scene::ShapeNode::Text
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
  Left,
  #[default]
  Center,
  Right,
}

impl TextAlign {
  /// How much of the room left over goes before the line
  fn fraction(self) -> f32 {
    match self {
      Self::Left => 0.0,
      Self::Center => 0.5,
      Self::Right => 1.0,
    }
  }
}

/// Where the lines of a [`ShapeNode::Text`] sit, together, up and down its box
///
/// [`ShapeNode::Text`]: crate::scene::ShapeNode::Text
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerticalAlign {
  Top,
  #[default]
  Middle,
  Bottom,
}

impl VerticalAlign {
  fn fraction(self) -> f32 {
    match self {
      Self::Top => 0.0,
      Self::Middle => 0.5,
      Self::Bottom => 1.0,
    }
  }
}

/// What a line of a [`ShapeNode::Text`] does where it's wider than its box
///
/// [`ShapeNode::Text`]: crate::scene::ShapeNode::Text
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextOverflow {
  /// Breaks between words onto the lines below
  #[default]
  Wrap,
  /// Stays on one line, cut short with "…" (or "..." in a font without it) where it would run past the box. Line breaks
  /// in the text still start new lines.
  Ellipsis,
  /// Stays on one line, and where it's wider than the box, slides back and forth to show all of it: it waits at its
  /// start, slides to its end, waits, and slides back, over the scene's time. It starts at the left whatever the
  /// alignment. A line that fits is aligned as usual. Line breaks in the text still start new lines.
  Scroll,
}

impl TextOverflow {
  pub(crate) fn is_wrap(&self) -> bool {
    *self == Self::Wrap
  }
}

/// Seconds a scrolling line waits at each end
const SCROLL_PAUSE: f32 = 1.0;
/// How fast a scrolling line slides, in its capital's heights a second
const SCROLL_SPEED: f32 = 4.0;

/// How far left a line `overflow` wider than its box has slid `time` seconds in, sliding at `speed`. It waits, slides
/// all the way, waits, and slides back, over and over.
fn scroll_offset(time: f32, overflow: f32, speed: f32) -> f32 {
  if overflow <= 0.0 || speed <= 0.0 {
    return 0.0;
  }
  let slide = overflow / speed;
  let at = time.max(0.0) % (2.0 * (SCROLL_PAUSE + slide));
  let out = (at - SCROLL_PAUSE).clamp(0.0, slide);
  let back = (at - 2.0 * SCROLL_PAUSE - slide).clamp(0.0, slide);
  (out - back) * speed
}

/// `text` laid out in a box `frame` wide and tall around the origin, at `size`, with y down. Lines are a line height
/// apart, and are aligned by their capitals: from the top of the first line's to the last line's baseline, or the
/// font's ascent for a font without an "H". A font's ascent can reach well above its capitals, which would push the
/// letters down from where they're aligned. Letters that go below the baseline hang past it. `spacing` is room added
/// between characters (x) and between lines (y), and can be negative.
///
/// In a pixel font, spacing is rounded to whole font pixels, and each line starts on a grid so it stays crisp wherever
/// the box and alignment put it. `moved_to` is where the box's center is in scene space when it's only moved, not
/// scaled or turned. Then the grid is whole scene units, as a display's pixels are, or the font's pixels where those are
/// smaller. Otherwise it's the font's pixels, counted from the box's top left. `time` is seconds since the scene
/// started, which a scrolling line slides over.
pub(crate) fn layout_text(
  font: &Font,
  text: &str,
  size: f32,
  frame: Vec2,
  align: TextAlign,
  vertical: VerticalAlign,
  overflow: TextOverflow,
  spacing: Vec2,
  moved_to: Option<Vec2>,
  time: f32,
) -> TextOutline {
  let pixel = font
    .pixel_size()
    .filter(|_| size > 0.0)
    .map(|pixels| size / pixels);
  let whole = |length: f32| pixel.map_or(length, |pixel| (length / pixel).round() * pixel);
  let kerning = whole(spacing.x);
  let lines = match overflow {
    TextOverflow::Wrap => wrap_text(font, text, size, kerning, frame.x),
    TextOverflow::Ellipsis => cut_text(font, text, size, kerning, frame.x),
    TextOverflow::Scroll => text
      .split('\n')
      .map(|line| line.trim_end_matches('\r').to_owned())
      .collect(),
  };
  let corner = -frame / 2.0;
  // the grid's size, and where one of its points is in local space
  let grid = pixel.map(|pixel| match moved_to {
    Some(center) => (pixel.min(1.0), -center),
    None => (pixel, corner),
  });
  let snap = |point: Vec2| {
    grid.map_or(point, |(step, from)| {
      from + ((point - from) / step).round() * step
    })
  };
  let cap = font.cap_height(size).unwrap_or_else(|| font.ascent(size));
  // whole font pixels apart, so every line is on the grid the first is
  let advance = whole(font.line_height(size) + spacing.y);
  let height = cap + advance * (lines.len() - 1) as f32;
  let top = vertical.fraction() * (frame.y - height);
  let placed = lines.iter().enumerate().map(|(i, line)| {
    let room = frame.x - font.measure(line, size, kerning).x;
    let x = match overflow {
      TextOverflow::Scroll if room < 0.0 => -scroll_offset(time, -room, SCROLL_SPEED * cap),
      _ => align.fraction() * room,
    };
    let y = top + cap + advance * i as f32;
    (line.as_str(), snap(corner + Vec2::new(x, y)))
  });
  font.outline(placed, size, kerning)
}

/// `text` as lines: one for each line break, each broken between words where the next word would run past `width`, with
/// `kerning` between characters. A word wider than `width` is a line to itself. Always at least one line.
pub fn wrap_text(font: &Font, text: &str, size: f32, kerning: f32, width: f32) -> Vec<String> {
  let mut lines = Vec::new();
  for paragraph in text
    .split('\n')
    .map(|paragraph| paragraph.trim_end_matches('\r'))
  {
    let mut line: Option<String> = None;
    for word in paragraph.split(' ') {
      line = Some(match line {
        None => word.into(),
        Some(line) => {
          let longer = format!("{line} {word}");
          if font.measure(&longer, size, kerning).x <= width {
            longer
          } else {
            lines.push(line);
            word.into()
          }
        }
      });
    }
    lines.extend(line);
  }
  lines
}

/// `text` as lines: one for each line break, each cut short with an ellipsis where it would run past `width`, with
/// `kerning` between characters. A line with no room for any of its characters is the ellipsis alone.
pub fn cut_text(font: &Font, text: &str, size: f32, kerning: f32, width: f32) -> Vec<String> {
  let ellipsis = if font.has_char('…') { "…" } else { "..." };
  let fits = |line: &str| font.measure(line, size, kerning).x <= width;
  let cut = |line: &str| {
    if fits(line) {
      return line.to_owned();
    }
    let ends = line.char_indices().map(|(at, _)| at).rev();
    ends
      .map(|end| format!("{}{ellipsis}", line[..end].trim_end()))
      .find(|cut| fits(cut))
      .unwrap_or_else(|| ellipsis.into())
  };
  text
    .split('\n')
    .map(|line| cut(line.trim_end_matches('\r')))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::scene::font::tests::pixel_font;

  #[test]
  fn lines_break_at_line_breaks_and_between_words_that_run_past_the_width() {
    let font = pixel_font();
    let letter = font.measure("A", 16.0, 0.0).x;
    assert_eq!(
      wrap_text(&font, "AB CD\nEF", 16.0, 0.0, 100.0 * letter),
      ["AB CD", "EF"]
    );
    assert_eq!(
      wrap_text(&font, "AB CD EF", 16.0, 0.0, 5.0 * letter),
      ["AB CD", "EF"]
    );
    assert_eq!(
      wrap_text(&font, "ABCDEFG H", 16.0, 0.0, 3.0 * letter),
      ["ABCDEFG", "H"]
    );
    assert_eq!(wrap_text(&font, "", 16.0, 0.0, 0.0), [""]);
    assert_eq!(
      wrap_text(&font, "A\r\n\nB", 16.0, 0.0, 10.0),
      ["A", "", "B"]
    );
  }

  #[test]
  fn a_line_too_wide_is_cut_short_with_an_ellipsis() {
    let font = pixel_font();
    let width = font.measure("ABC...", 8.0, 0.0).x;
    assert_eq!(cut_text(&font, "ABCDEFG", 8.0, 0.0, width), ["ABC..."]);
    assert_eq!(cut_text(&font, "ABC", 8.0, 0.0, width), ["ABC"]);
  }

  #[test]
  fn a_cut_drops_the_space_before_the_ellipsis_and_keeps_line_breaks() {
    let font = pixel_font();
    let width = font.measure("AB...", 8.0, 0.0).x;
    assert_eq!(
      cut_text(&font, "AB CDEF\nA", 8.0, 0.0, width),
      ["AB...", "A"]
    );
  }

  #[test]
  fn a_line_with_no_room_is_the_ellipsis_alone() {
    assert_eq!(cut_text(&pixel_font(), "ABCDEFG", 8.0, 0.0, 1.0), ["..."]);
  }

  #[test]
  fn a_scrolling_line_waits_slides_to_its_end_waits_and_slides_back() {
    // 10 over at 5 a second: 1s waiting, 2s sliding, each way
    assert_eq!(scroll_offset(0.5, 10.0, 5.0), 0.0);
    assert_eq!(scroll_offset(2.0, 10.0, 5.0), 5.0);
    assert_eq!(scroll_offset(3.5, 10.0, 5.0), 10.0);
    assert_eq!(scroll_offset(5.0, 10.0, 5.0), 5.0);
    assert_eq!(scroll_offset(6.0, 10.0, 5.0), 0.0);
    assert_eq!(scroll_offset(8.0, 10.0, 5.0), 5.0);
    // a line that fits doesn't move
    assert_eq!(scroll_offset(2.0, 0.0, 5.0), 0.0);
  }

  #[test]
  fn a_line_too_wide_to_scroll_stays_whole_and_one_that_fits_is_aligned() {
    let font = pixel_font();
    let letter = font.measure("A", 16.0, 0.0).x;
    let frame = Vec2::new(3.0 * letter, 100.0);
    let left = |text: &str, time: f32| {
      layout_text(
        &font,
        text,
        16.0,
        frame,
        TextAlign::Right,
        VerticalAlign::Middle,
        TextOverflow::Scroll,
        Vec2::ZERO,
        None,
        time,
      )
      .extent()
      .min
      .x
    };
    // too wide: starts at the left whatever the alignment, then slides left
    let start = left("ABCDEF", 0.0);
    assert!((start - -frame.x / 2.0).abs() < 1.0);
    assert!(left("ABCDEF", SCROLL_PAUSE + 0.5) < start);
    // fits: right-aligned, and still
    assert!(left("A", 0.0) > 0.0);
    assert_eq!(left("A", 0.0), left("A", 3.0));
  }

  #[test]
  fn kerning_counts_toward_where_lines_break() {
    let font = pixel_font();
    let letter = font.measure("A", 16.0, 0.0).x;
    assert_eq!(
      wrap_text(&font, "AB CD", 16.0, 0.0, 5.0 * letter),
      ["AB CD"]
    );
    assert_eq!(
      wrap_text(&font, "AB CD", 16.0, 1.0, 5.0 * letter),
      ["AB", "CD"]
    );
  }
}
