use chrono::{Local, TimeZone};
use frontbox_core::prelude::*;
use frontbox_scene::OpenError;
use frontbox_scene::prelude::*;

use crate::operator_menu::dmd_parts::{
  self, CONFIRM_SENDS, HEADING_SENDS, HIGHLIGHT_SENDS, ROW_HEIGHT, ROW_SENDS, ROWS_SHOWN,
  ShownParts, first_row_shown,
};
use crate::operator_menu::metrics_report_system::count_text;
use crate::operator_menu::{CounterView, MetricsReport, MetricsReportView};

type Part = dmd_parts::Part<Fragment>;

/// Left edge of the bars, in pixels
const BARS_LEFT: f32 = 4.0;
/// Width the bars are spread over
const BARS_WIDTH: f32 = 120.0;
/// Where the bars stand
const BARS_BOTTOM: f32 = 23.0;
/// Height of the tallest bar
const BARS_HEIGHT: f32 = 12.0;
/// How long each line of a counter's totals shows before the next takes its turn
const TOTALS_TURN: Duration = Duration::from_secs(3);
/// The admin palette's data hues on a dark ground, from 1 to 8, as in the console (`doc/admin-colors.md`)
const DATA_HUES: [[u8; 3]; 8] = [
  [0x46, 0x8d, 0xdf],
  [0xdc, 0x6f, 0x3e],
  [0x38, 0xa5, 0x89],
  [0xcb, 0x91, 0x38],
  [0xd7, 0x5b, 0x8b],
  [0x39, 0xa8, 0x3d],
  [0x98, 0x8b, 0xe3],
  [0xe0, 0x6c, 0x6b],
];

/// Shows the metrics report on the DMD while it runs. It only draws: [`MetricsReportSystem`] takes the buttons and
/// reads the metrics, and this shows the [`MetricsReport`] state it publishes.
///
/// [`MetricsReportSystem`]: crate::operator_menu::MetricsReportSystem
///
/// Its lists are drawn with the operator menu's fragments (`frame`, `highlight`, `heading`, `row` and `confirm` in
/// `frontbox/128x32/menu/` unless [`list_scene_folder`](Self::list_scene_folder) names another), so they look like the
/// menu. A counter is drawn with `counter`, `bar` and `day_mark` in `frontbox/128x32/metrics/` unless
/// [`scene_folder`](Self::scene_folder) names another, over the menu's `frame`. The code sets their variables:
///
/// - `counter`: `label`; `count`; `left_label`, `left_value`, `right_label` and `right_value`, the totals beneath
///   the bars; `totals_shown`, and `prompt_shown` while it asks whether to reset the counter. The totals (Today, and
///   the range) take turns with what it counted per game over the range (Avg, and the share of Games it counted in,
///   once a game has been played in it) and, for a reset counter, with when it was reset and its total over all time
///   (Reset, and Life).
/// - `bar`: `position` (its center), `width`, `height`, and `color` (its category's hue, as in the console), one for
///   each bar with a count
/// - `day_mark`: `position`, in the gap before each bar that starts at midnight
///
/// ```rust,ignore
/// app.system(MetricsReportSystem::new());
/// app.system(DmdMetricsReportScreenSystem::new());
/// ```
pub struct DmdMetricsReportScreenSystem {
  list_folder: String,
  folder: String,
  /// Of every layer it draws
  z: i8,
  /// Opened when the system spawns. `None` if any of them couldn't be, and then nothing is drawn.
  fragments: Option<Fragments>,
  shown: ShownParts<Fragment>,
  /// The view last shown. `None` while the report isn't running.
  last: Option<MetricsReportView>,
  /// Which line of a counter's totals shows, counting through `totals_lines`
  line_shown: usize,
  /// Until the next line of a counter's totals takes its turn
  turn_left: Duration,
}

impl DmdMetricsReportScreenSystem {
  pub fn new() -> Self {
    Self {
      list_folder: "frontbox/128x32/menu".into(),
      folder: "frontbox/128x32/metrics".into(),
      z: i8::MAX,
      fragments: None,
      shown: ShownParts::new(),
      last: None,
      line_shown: 0,
      turn_left: TOTALS_TURN,
    }
  }

  /// Reads the fragments the lists are drawn with from `folder`, in place of the operator menu's
  pub fn list_scene_folder(mut self, folder: impl Into<String>) -> Self {
    self.list_folder = folder.into();
    self
  }

  /// Reads `counter`, `bar` and `day_mark` from `folder`
  pub fn scene_folder(mut self, folder: impl Into<String>) -> Self {
    self.folder = folder.into();
    self
  }

  /// Draws the report at `z` among everything on the display. It's on top of everything unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Shows `view`, or nothing for `None`
  fn draw(&mut self, view: Option<MetricsReportView>, ctx: &SystemContext) {
    let Some(view) = view else {
      if self.last.take().is_some() {
        self.shown.clear(ctx);
      }
      return;
    };
    let Some(fragments) = &self.fragments else {
      return;
    };

    // the highlight moved within the same list, so it slides there
    let slide = matches!(
      (&self.last, &view),
      (
        Some(MetricsReportView::List { heading: last_heading, highlighted: last, .. }),
        MetricsReportView::List { heading, highlighted, .. },
      ) if last_heading == heading && last != highlighted
    );
    if !matches!(&view, MetricsReportView::Counter(_)) {
      self.line_shown = 0;
      self.turn_left = TOTALS_TURN;
    }
    let parts = parts(&view, self.line_shown, fragments);
    self.shown.show(
      &parts,
      slide,
      self.z,
      |fragment| fragments.scene(fragment),
      ctx,
    );
    self.last = Some(view);
  }
}

impl Default for DmdMetricsReportScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for DmdMetricsReportScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the metrics report on the DMD while an operator looks at it")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    match Fragments::open(&ctx.resources, &self.list_folder, &self.folder) {
      Ok(fragments) => self.fragments = Some(fragments),
      Err(error) => log::error!(
        target: "frontbox::display",
        "The metrics report can't be drawn: {error}{}",
        frontbox_display::bundle_hint(&self.folder)
      ),
    }
    self.draw(ctx.states.get::<MetricsReport>().0, ctx);
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    // the lines of a counter's totals take turns
    let Some(MetricsReportView::Counter(counter)) = &self.last else {
      return;
    };
    let lines = totals_lines(counter).len();
    if lines < 2 || counter.confirming {
      return;
    }
    self.turn_left = self.turn_left.saturating_sub(delta);
    if self.turn_left.is_zero() {
      self.turn_left = TOTALS_TURN;
      self.line_shown = (self.line_shown + 1) % lines;
      let view = self.last.take();
      self.draw(view, ctx);
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<MetricsReport>>() {
      self.draw(changed.to.0.clone(), ctx);
    }
  }
}

/// What `view` shows, in the order it's drawn
fn parts(view: &MetricsReportView, line_shown: usize, fragments: &Fragments) -> Vec<Part> {
  match view {
    MetricsReportView::Confirm { label } => {
      vec![Part::new(Fragment::Confirm, 0).variable("label", label.as_str())]
    }
    MetricsReportView::List {
      heading,
      rows,
      highlighted,
    } => {
      // the heading is the first line, above the rows
      let lines = rows.len() + 1;
      let highlighted_line = highlighted + 1;
      let first = first_row_shown(highlighted_line, lines);
      let offset = Vec2::new(0.0, (highlighted_line - first) as f32 * ROW_HEIGHT);
      let mut parts = vec![
        Part::new(Fragment::Frame, 0),
        Part::new(Fragment::Highlight, 0).eased("offset", offset),
      ];
      for line in first..(first + ROWS_SHOWN).min(lines) {
        let shown_at = line - first;
        if line == 0 {
          parts.push(Part::new(Fragment::Heading, shown_at).variable("text", heading.as_str()));
          continue;
        }
        let row = &rows[line - 1];
        parts.push(
          Part::new(Fragment::Row, shown_at)
            .row(&row.label, &row.value, row.opens, false)
            .highlighted(&fragments.row, line == highlighted_line),
        );
      }
      parts
    }
    MetricsReportView::Counter(counter) => counter_parts(counter, line_shown),
  }
}

/// A line of a counter's totals beneath its bars: a label and a value on the left, then on the right
#[derive(Debug, Clone, PartialEq)]
struct TotalsLine {
  left: (String, String),
  right: (String, String),
}

impl TotalsLine {
  fn new(left: (&str, String), right: (&str, String)) -> Self {
    Self {
      left: (left.0.into(), left.1),
      right: (right.0.into(), right.1),
    }
  }
}

/// The lines of a counter's totals beneath its bars, which take turns
fn totals_lines(counter: &CounterView) -> Vec<TotalsLine> {
  let bars = &counter.bars;
  let mut lines = vec![TotalsLine::new(
    ("Today", count_text(bars.today)),
    (bars.range.label(), count_text(bars.in_range)),
  )];
  if bars.games > 0 {
    lines.push(TotalsLine::new(
      ("Avg", per_game(bars.in_games, bars.games)),
      ("Games", percent(bars.games_counted_in, bars.games)),
    ));
  }
  if let Some(reset) = counter.reset {
    lines.push(TotalsLine::new(
      ("Reset", day_of(reset.at)),
      ("Life", count_text(reset.lifetime)),
    ));
  }
  lines
}

fn counter_parts(counter: &CounterView, line_shown: usize) -> Vec<Part> {
  let bars = &counter.bars;
  let lines = totals_lines(counter);
  let line = &lines[line_shown % lines.len()];
  let mut parts = vec![
    Part::new(Fragment::Frame, 0),
    Part::new(Fragment::Counter, 0)
      .variable("label", counter.label.as_str())
      .variable("count", count_text(counter.count).as_str())
      .variable("left_label", line.left.0.as_str())
      .variable("left_value", line.left.1.as_str())
      .variable("right_label", line.right.0.as_str())
      .variable("right_value", line.right.1.as_str())
      .variable("totals_shown", !counter.confirming)
      .variable("prompt_shown", counter.confirming),
  ];

  // each bar a whole number of pixels wide, with a pixel's gap, centered in the space for them
  let count = bars.counts.len().max(1);
  let pitch = (BARS_WIDTH / count as f32).floor();
  let left_edge = BARS_LEFT + ((BARS_WIDTH - pitch * count as f32) / 2.0).floor();
  for &bar in &bars.day_starts {
    let x = left_edge + bar as f32 * pitch - 1.0;
    parts.push(
      Part::new(Fragment::DayMark, 0).variable("position", Vec2::new(x + 0.5, BARS_BOTTOM - 6.5)),
    );
  }
  let tallest = bars.counts.iter().copied().max().unwrap_or(0);
  for (bar, &value) in bars.counts.iter().enumerate() {
    if value == 0 {
      continue;
    }
    // at least a pixel, so a bar that counted anything shows
    let height = ((value as f32 / tallest as f32) * BARS_HEIGHT)
      .round()
      .max(1.0);
    // bars a pixel wide (90 days) have no gap between them
    let width = if pitch >= 2.0 { pitch - 1.0 } else { pitch };
    let [r, g, b] = DATA_HUES[(counter.hue.max(1) as usize - 1).min(DATA_HUES.len() - 1)];
    let x = left_edge + bar as f32 * pitch;
    parts.push(
      Part::new(Fragment::Bar, 0)
        .variable(
          "position",
          Vec2::new(x + width / 2.0, BARS_BOTTOM - height / 2.0),
        )
        .variable("width", width)
        .variable("height", height)
        .variable("color", Rgba([r, g, b, 255])),
    );
  }
  parts
}

/// An average, to a tenth under 10 ("2.4") and whole above ("1,350")
fn per_game(count: u64, games: u32) -> String {
  let average = count as f64 / games as f64;
  if average < 10.0 {
    format!("{average:.1}")
  } else {
    count_text(average.round() as u64)
  }
}

/// A share as a whole percent, or "<1%" for one too small to round up to 1
fn percent(part: u32, whole: u32) -> String {
  let share = part as f64 / whole as f64 * 100.0;
  if part > 0 && share < 1.0 {
    "<1%".into()
  } else {
    format!("{}%", share.round())
  }
}

/// The local day of a time in milliseconds since the Unix epoch, as "Dec 4"
fn day_of(millis: u64) -> String {
  Local
    .timestamp_millis_opt(millis as i64)
    .single()
    .map_or_else(String::new, |time| time.format("%b %-d").to_string())
}

/// The report's fragments, opened from the content folder or the bundled scenes
struct Fragments {
  frame: Scene,
  highlight: Scene,
  heading: Scene,
  row: Scene,
  confirm: Scene,
  counter: Scene,
  bar: Scene,
  day_mark: Scene,
}

impl Fragments {
  fn open(resources: &Resources, list_folder: &str, folder: &str) -> Result<Self, OpenError> {
    let open = |folder: &str, name: &str, sends: Sends| {
      let path = format!("{folder}/{name}.scene");
      let scene = Scene::open(resources, &path)?;
      sends.log_mismatches(&path, &scene);
      Ok(scene)
    };
    Ok(Self {
      frame: open(list_folder, "frame", Sends { variables: &[] })?,
      highlight: open(list_folder, "highlight", HIGHLIGHT_SENDS)?,
      heading: open(list_folder, "heading", HEADING_SENDS)?,
      row: open(list_folder, "row", ROW_SENDS)?,
      confirm: open(list_folder, "confirm", CONFIRM_SENDS)?,
      counter: open(folder, "counter", COUNTER_SENDS)?,
      bar: open(folder, "bar", BAR_SENDS)?,
      day_mark: open(folder, "day_mark", DAY_MARK_SENDS)?,
    })
  }

  fn scene(&self, fragment: Fragment) -> &Scene {
    match fragment {
      Fragment::Frame => &self.frame,
      Fragment::Highlight => &self.highlight,
      Fragment::Heading => &self.heading,
      Fragment::Row => &self.row,
      Fragment::Confirm => &self.confirm,
      Fragment::Counter => &self.counter,
      Fragment::Bar => &self.bar,
      Fragment::DayMark => &self.day_mark,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fragment {
  Frame,
  Highlight,
  Heading,
  Row,
  Confirm,
  Counter,
  Bar,
  DayMark,
}

const COUNTER_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "label",
      sent_as: VariableType::Text,
      values: &[],
      about: "The counter's name",
    },
    SentVariable {
      name: "count",
      sent_as: VariableType::Text,
      values: &[],
      about: "What it has counted since it was last reset",
    },
    SentVariable {
      name: "left_label",
      sent_as: VariableType::Text,
      values: &[],
      about: "What the left value beneath the bars is: Today, Avg (per game), or Reset",
    },
    SentVariable {
      name: "left_value",
      sent_as: VariableType::Text,
      values: &[],
      about: "Today's count, the average per game over the range, or the day it was last reset",
    },
    SentVariable {
      name: "right_label",
      sent_as: VariableType::Text,
      values: &[],
      about: "What the right value beneath the bars is: the range (30d), Games, or Life",
    },
    SentVariable {
      name: "right_value",
      sent_as: VariableType::Text,
      values: &[],
      about: "The count over the range, the share of its games it counted in, or its total over all time",
    },
    SentVariable {
      name: "totals_shown",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether the totals beneath the bars show",
    },
    SentVariable {
      name: "prompt_shown",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether it's asking to reset the counter",
    },
  ],
};

const BAR_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "position",
      sent_as: VariableType::Vec2,
      values: &[],
      about: "The center of the bar",
    },
    SentVariable {
      name: "width",
      sent_as: VariableType::Number,
      values: &[],
      about: "The bar's width in pixels",
    },
    SentVariable {
      name: "height",
      sent_as: VariableType::Number,
      values: &[],
      about: "The bar's height in pixels",
    },
    SentVariable {
      name: "color",
      sent_as: VariableType::Color,
      values: &[],
      about: "The hue of the counter's category, as the console charts it",
    },
  ],
};

const DAY_MARK_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "position",
    sent_as: VariableType::Vec2,
    values: &[],
    about: "The center of the mark",
  }],
};

#[cfg(test)]
mod tests {
  use super::*;
  use crate::operator_menu::{CounterReset, MetricBars, MetricsReportRow};

  fn bundled() -> Fragments {
    Fragments::open(
      &crate::scenes::bundle(),
      "frontbox/128x32/menu",
      "frontbox/128x32/metrics",
    )
    .unwrap()
  }

  fn counter(counts: Vec<u64>, day_starts: Vec<usize>) -> CounterView {
    CounterView {
      label: "Ball Saves".into(),
      hue: 3,
      count: 1234,
      reset: None,
      bars: MetricBars {
        range: BarRange::ThreeDays,
        in_range: counts.iter().sum(),
        counts,
        day_starts,
        today: 7,
        ..MetricBars::default()
      },
      confirming: false,
    }
  }

  fn variable<'a>(part: &'a Part, name: &str) -> Option<&'a Value> {
    part
      .variables
      .iter()
      .find(|(n, _)| n == name)
      .map(|(_, value)| value)
  }

  #[test]
  fn the_bundled_fragments_fit_what_is_sent() {
    let fragments = bundled();
    for (scene, sends) in [
      (&fragments.counter, COUNTER_SENDS),
      (&fragments.bar, BAR_SENDS),
      (&fragments.day_mark, DAY_MARK_SENDS),
    ] {
      assert_eq!(sends.check(scene), []);
    }
  }

  #[test]
  fn a_list_is_the_frame_the_highlight_the_heading_then_its_rows() {
    let view = MetricsReportView::List {
      heading: "Metrics".into(),
      rows: vec![
        MetricsReportRow {
          label: "Games".into(),
          value: String::new(),
          opens: true,
        };
        5
      ],
      highlighted: 0,
    };
    let fragments: Vec<_> = parts(&view, 0, &bundled())
      .iter()
      .map(|part| (part.fragment, part.row))
      .collect();
    assert_eq!(
      fragments,
      [
        (Fragment::Frame, 0),
        (Fragment::Highlight, 0),
        (Fragment::Heading, 0),
        (Fragment::Row, 1),
        (Fragment::Row, 2),
        (Fragment::Row, 3),
      ]
    );
  }

  #[test]
  fn bars_are_scaled_to_the_tallest_and_empty_ones_left_out() {
    let mut counts = vec![0; 24];
    counts[0] = 10;
    counts[1] = 5;
    counts[23] = 1;
    let parts = counter_parts(&counter(counts, vec![8]), 0);
    let bars: Vec<_> = parts
      .iter()
      .filter(|part| part.fragment == Fragment::Bar)
      .collect();
    assert_eq!(bars.len(), 3);
    assert_eq!(variable(bars[0], "height"), Some(&Value::from(12.0)));
    assert_eq!(variable(bars[1], "height"), Some(&Value::from(6.0)));
    assert_eq!(variable(bars[2], "height"), Some(&Value::from(1.0)));
    // 24 bars of 5 pixels fill the 120: 4 wide with a gap, the first from x 4
    assert_eq!(variable(bars[0], "width"), Some(&Value::from(4.0)));
    assert_eq!(
      variable(bars[0], "position"),
      Some(&Value::from(Vec2::new(6.0, 17.0)))
    );
    let marks = parts
      .iter()
      .filter(|part| part.fragment == Fragment::DayMark)
      .count();
    assert_eq!(marks, 1);
  }

  #[test]
  fn a_reset_counter_takes_turns_showing_when() {
    let mut view = counter(vec![1; 24], vec![]);
    view.reset = Some(CounterReset {
      at: 0,
      lifetime: 18204,
    });
    let totals = counter_parts(&view, 0);
    assert_eq!(
      variable(&totals[1], "left_label"),
      Some(&Value::from("Today"))
    );
    assert_eq!(variable(&totals[1], "left_value"), Some(&Value::from("7")));
    assert_eq!(
      variable(&totals[1], "right_label"),
      Some(&Value::from("3d"))
    );
    assert_eq!(
      variable(&totals[1], "right_value"),
      Some(&Value::from("24"))
    );
    let reset = counter_parts(&view, 1);
    assert_eq!(
      variable(&reset[1], "right_value"),
      Some(&Value::from("18,204"))
    );
  }

  #[test]
  fn once_games_are_played_the_totals_take_turns_with_per_game() {
    let mut view = counter(vec![1; 24], vec![]);
    view.bars.games = 40;
    view.bars.in_games = 96;
    view.bars.games_counted_in = 2;
    view.reset = Some(CounterReset {
      at: 0,
      lifetime: 18204,
    });
    assert_eq!(totals_lines(&view).len(), 3);
    let parts = counter_parts(&view, 1);
    assert_eq!(variable(&parts[1], "left_value"), Some(&Value::from("2.4")));
    assert_eq!(variable(&parts[1], "right_value"), Some(&Value::from("5%")));
  }

  #[test]
  fn averages_and_shares_are_rounded_for_the_display() {
    assert_eq!(per_game(96, 40), "2.4");
    assert_eq!(per_game(54000, 40), "1,350");
    assert_eq!(percent(1, 400), "<1%");
    assert_eq!(percent(0, 400), "0%");
    assert_eq!(percent(400, 400), "100%");
  }

  #[test]
  fn bars_a_pixel_wide_have_no_gap() {
    let parts = counter_parts(&counter(vec![1; 90], vec![]), 0);
    let bar = parts
      .iter()
      .find(|part| part.fragment == Fragment::Bar)
      .unwrap();
    assert_eq!(variable(bar, "width"), Some(&Value::from(1.0)));
  }

  #[test]
  fn asking_to_reset_hides_the_totals() {
    let mut view = counter(vec![1; 24], vec![]);
    view.confirming = true;
    let parts = counter_parts(&view, 0);
    assert_eq!(
      variable(&parts[1], "prompt_shown"),
      Some(&Value::from(true))
    );
    assert_eq!(
      variable(&parts[1], "totals_shown"),
      Some(&Value::from(false))
    );
  }
}
