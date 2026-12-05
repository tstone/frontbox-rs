use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Local, NaiveTime};
use frontbox_core::prelude::*;
use frontbox_gfx::scene::NumberFormat;

use crate::coin_door::{CoinDoor, MenuButton, MenuButtonPressed, MenuButtonReleased};
use crate::configs;
use crate::operator_menu::MetricsReport;
use crate::operator_menu::operator_menu_system::{
  BACK_SOUND, DEC_SOUND, INC_SOUND, NOT_ALLOWED_SOUND, SELECT_SOUND, play_sound,
};

/// The most games looked back over for dead switches
const DEAD_SWITCH_MOST_GAMES: u32 = 500;
/// The row that lists switches that haven't been hit lately
const DEAD_SWITCHES_LABEL: &str = "Dead Switches";

/// A report of the machine's metrics for an operator: each counter by category, a counter's counts over time as bars,
/// and switches that haven't been hit lately. It's a tool started from the operator menu, which it takes the
/// [`MachineProgram`] slot over from. Back goes up a level, and from the top ends it and gives the slot back. Closing
/// the coin door ends it too.
///
/// - The top level lists the categories, then [Dead Switches](#dead-switches).
/// - A category lists its counters with what each has counted since it was last reset, then a row that resets them
///   all.
/// - A counter shows its count, and bars of what it counted over the last 3 days. Inc zooms in (24 hours) and dec
///   zooms out (2 weeks, 30 days, 90 days, a year, then all of it). Beneath the bars, its totals take turns with
///   what it counted per game over the range. Select resets it, once confirmed with select again; back cancels.
///
/// ## Dead Switches
///
/// Each switch that hasn't been hit in the last `configs::DEAD_SWITCH_GAMES` games, worst first. A switch that isn't
/// hit in most games (the tilt bob, the coin door, a feature that's hard to reach) is left out by marking it
/// `infrequently_hit()` in the hardware definition.
///
/// It reads history straight from the metrics database (`ctx.metrics`), which trails what's been recorded by up to
/// one flush. It draws nothing: it publishes what to show as the [`MetricsReport`] state, and
/// [`DmdMetricsReportScreenSystem`](crate::operator_menu::DmdMetricsReportScreenSystem) shows it.
///
/// ```rust,ignore
/// app.system(MetricsReportSystem::new());
/// app.system(DmdMetricsReportScreenSystem::new());
///
/// MenuSection::root().action("Metrics", |ctx| {
///   ctx.systems.with::<MetricsReportSystem, _>(|report| report.start(ctx.into()));
/// })
/// ```
pub struct MetricsReportSystem {
  handle: SystemHandle,
  /// It holds the slot
  running: bool,
  /// The select button is still down from the press that started the report, which the report also hears. Buttons
  /// do nothing until it's let go.
  select_held_from_start: bool,
  /// Every counter's totals, read when the report started, and kept up to date with resets made from it
  totals: Result<Vec<CounterTotal>, MetricsReadError>,
  page: Page,
}

impl MetricsReportSystem {
  pub fn new() -> Self {
    Self {
      handle: SystemHandle::default(),
      running: false,
      select_held_from_start: false,
      totals: Ok(Vec::new()),
      page: Page::Categories { highlighted: 0 },
    }
  }

  /// Starts the report, taking over from whatever the machine is running until back ends it
  pub fn start(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    log::info!(target: "frontbox::metrics", "Metrics report started");
    ctx.slots.take_over::<MachineProgram>();
    self.running = true;
    self.select_held_from_start = true;
    self.totals = ctx.metrics.totals();
    self.page = Page::Categories { highlighted: 0 };
    self.publish(ctx);
  }

  /// What the report shows, or `None` while it isn't running
  fn view(&self) -> Option<MetricsReportView> {
    if !self.running {
      return None;
    }
    let totals = match &self.totals {
      Ok(totals) => totals,
      Err(error) => {
        let message = match error {
          MetricsReadError::NoHistory => "No metrics are kept",
          MetricsReadError::Failed(_) => "Metrics couldn't be read",
        };
        return Some(MetricsReportView::List {
          heading: "Metrics".into(),
          rows: vec![MetricsReportRow::text(message, "")],
          highlighted: 0,
        });
      }
    };

    Some(match &self.page {
      Page::Categories { highlighted } => {
        let mut rows: Vec<_> = categories(totals)
          .into_iter()
          .map(|category| MetricsReportRow::opens(category_name(category)))
          .collect();
        rows.push(MetricsReportRow::opens(DEAD_SWITCHES_LABEL));
        MetricsReportView::List {
          heading: "Metrics".into(),
          rows,
          highlighted: *highlighted,
        }
      }
      Page::Counters {
        category,
        highlighted,
        confirming,
      } => {
        let name = category_name(category.as_deref());
        if *confirming {
          return Some(MetricsReportView::Confirm {
            label: format!("Reset all {name}"),
          });
        }
        let mut rows: Vec<_> = in_category(totals, category.as_deref())
          .map(|counter| MetricsReportRow::text(&counter.label, &count_text(counter.since_reset)))
          .collect();
        rows.push(MetricsReportRow::opens(&format!("Reset all {name}")));
        MetricsReportView::List {
          heading: name.into(),
          rows,
          highlighted: *highlighted,
        }
      }
      Page::Counter {
        metric,
        bars,
        confirming,
        ..
      } => {
        let counter = totals.iter().find(|counter| counter.metric == *metric)?;
        MetricsReportView::Counter(CounterView {
          label: counter.label.clone(),
          hue: counter.hue,
          count: counter.since_reset,
          reset: counter.reset_at.map(|at| CounterReset {
            at,
            lifetime: counter.total,
          }),
          bars: bars.clone(),
          confirming: *confirming,
        })
      }
      Page::DeadSwitches { rows, highlighted } => MetricsReportView::List {
        heading: DEAD_SWITCHES_LABEL.into(),
        rows: rows.clone(),
        highlighted: *highlighted,
      },
    })
  }

  /// Sets [`MetricsReport`] to what the report shows now. Called after anything that can change it.
  fn publish(&self, ctx: &SystemContext) {
    ctx.states.set(MetricsReport(self.view()));
  }

  fn end(&mut self, ctx: &SystemContext) {
    log::info!(target: "frontbox::metrics", "Metrics report ended");
    self.running = false;
    ctx.slots.release::<MachineProgram>();
  }

  fn pressed(&mut self, pressed: &MenuButtonPressed, ctx: &SystemContext) {
    let Ok(totals) = &self.totals else {
      if pressed.button == MenuButton::Back {
        self.end(ctx);
      }
      return;
    };
    let rows = self.view().map_or(0, |view| view.rows());

    match (&mut self.page, pressed.button) {
      // moving through a list
      (
        Page::Counters {
          confirming: false,
          highlighted,
          ..
        },
        MenuButton::Inc,
      )
      | (Page::Categories { highlighted }, MenuButton::Inc)
      | (Page::DeadSwitches { highlighted, .. }, MenuButton::Inc) => {
        if *highlighted + 1 < rows {
          *highlighted += 1;
          play_sound(INC_SOUND, ctx);
        } else if !pressed.repeated {
          play_sound(NOT_ALLOWED_SOUND, ctx);
        }
      }
      (
        Page::Counters {
          confirming: false,
          highlighted,
          ..
        },
        MenuButton::Dec,
      )
      | (Page::Categories { highlighted }, MenuButton::Dec)
      | (Page::DeadSwitches { highlighted, .. }, MenuButton::Dec) => {
        if *highlighted > 0 {
          *highlighted -= 1;
          play_sound(DEC_SOUND, ctx);
        } else if !pressed.repeated {
          play_sound(NOT_ALLOWED_SOUND, ctx);
        }
      }

      (Page::Categories { highlighted }, MenuButton::Select) => {
        let categories = categories(totals);
        let opened = match categories.get(*highlighted) {
          Some(category) => Page::Counters {
            category: category.map(str::to_string),
            highlighted: 0,
            confirming: false,
          },
          None => Page::DeadSwitches {
            rows: dead_switch_rows(ctx),
            highlighted: 0,
          },
        };
        self.page = opened;
        play_sound(SELECT_SOUND, ctx);
      }
      (Page::Categories { .. }, MenuButton::Back) => {
        play_sound(BACK_SOUND, ctx);
        self.end(ctx);
      }

      (
        Page::Counters {
          category,
          highlighted,
          confirming,
        },
        MenuButton::Select,
      ) => {
        let counters: Vec<_> = in_category(totals, category.as_deref()).collect();
        if *confirming {
          let category = category.clone();
          self.reset_category(category.as_deref(), ctx);
          if let Page::Counters { confirming, .. } = &mut self.page {
            *confirming = false;
          }
        } else if let Some(counter) = counters.get(*highlighted) {
          let metric = counter.metric.clone();
          let category = category.clone();
          let highlighted = *highlighted;
          self.page = Page::Counter {
            bars: read_bars(&metric, BarRange::default(), ctx),
            metric,
            category,
            highlighted,
            confirming: false,
          };
        } else {
          *confirming = true;
        }
        play_sound(SELECT_SOUND, ctx);
      }
      (Page::Counters { confirming, .. }, MenuButton::Back) if *confirming => {
        *confirming = false;
        play_sound(BACK_SOUND, ctx);
      }
      (Page::Counters { category, .. }, MenuButton::Back) => {
        let index = categories(totals)
          .iter()
          .position(|c| *c == category.as_deref())
          .unwrap_or(0);
        self.page = Page::Categories { highlighted: index };
        play_sound(BACK_SOUND, ctx);
      }

      (
        Page::Counter {
          confirming: false,
          metric,
          bars,
          ..
        },
        MenuButton::Inc | MenuButton::Dec,
      ) => {
        if pressed.repeated {
          return;
        }
        let range = match pressed.button {
          MenuButton::Inc => bars.range.zoomed_in(),
          _ => bars.range.zoomed_out(),
        };
        if range == bars.range {
          play_sound(NOT_ALLOWED_SOUND, ctx);
        } else {
          *bars = read_bars(metric, range, ctx);
          play_sound(
            match pressed.button {
              MenuButton::Inc => INC_SOUND,
              _ => DEC_SOUND,
            },
            ctx,
          );
        }
      }
      (
        Page::Counter {
          confirming, metric, ..
        },
        MenuButton::Select,
      ) => {
        if *confirming {
          let metric = metric.clone();
          self.reset_counter(&metric, ctx);
          if let Page::Counter { confirming, .. } = &mut self.page {
            *confirming = false;
          }
        } else {
          *confirming = true;
        }
        play_sound(SELECT_SOUND, ctx);
      }
      (Page::Counter { confirming, .. }, MenuButton::Back) if *confirming => {
        *confirming = false;
        play_sound(BACK_SOUND, ctx);
      }
      (
        Page::Counter {
          category,
          highlighted,
          ..
        },
        MenuButton::Back,
      ) => {
        self.page = Page::Counters {
          category: category.clone(),
          highlighted: *highlighted,
          confirming: false,
        };
        play_sound(BACK_SOUND, ctx);
      }

      (Page::DeadSwitches { .. }, MenuButton::Back) => {
        let index = categories(totals).len();
        self.page = Page::Categories { highlighted: index };
        play_sound(BACK_SOUND, ctx);
      }

      _ => {}
    }
  }

  fn reset_counter(&mut self, metric: &str, ctx: &SystemContext) {
    log::info!(target: "frontbox::metrics", "Reset counter {metric}");
    ctx.metrics.reset_counter(metric);
    // the reset is written in the background, so it's shown from here
    if let Ok(totals) = &mut self.totals {
      for counter in totals.iter_mut().filter(|c| c.metric == metric) {
        reset(counter);
      }
    }
  }

  fn reset_category(&mut self, category: Option<&str>, ctx: &SystemContext) {
    let Some(category) = category else {
      // uncategorized counters have no category to reset by, so they're reset one at a time
      let metrics: Vec<String> = match &self.totals {
        Ok(totals) => in_category(totals, None)
          .map(|c| c.metric.clone())
          .collect(),
        Err(_) => Vec::new(),
      };
      for metric in metrics {
        self.reset_counter(&metric, ctx);
      }
      return;
    };
    log::info!(target: "frontbox::metrics", "Reset every counter in {category}");
    ctx.metrics.reset_category(category);
    if let Ok(totals) = &mut self.totals {
      for counter in totals
        .iter_mut()
        .filter(|c| c.category.as_deref() == Some(category))
      {
        reset(counter);
      }
    }
  }
}

impl Default for MetricsReportSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for MetricsReportSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the machine's metrics to an operator, from the operator menu")
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.slots.holds::<MachineProgram>()
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  /// Something took the slot over from the report
  fn on_deactivate(&mut self, ctx: &SystemContext) {
    self.running = false;
    self.publish(ctx);
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.running = true;
    self.publish(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(released) = event.downcast_ref::<MenuButtonReleased>() {
      if released.button == MenuButton::Select {
        self.select_held_from_start = false;
      }
      return;
    } else if let Some(pressed) = event.downcast_ref::<MenuButtonPressed>() {
      if self.select_held_from_start {
        // the press the menu started the report with
        return;
      }
      self.pressed(pressed, ctx);
    } else if let Some(door) = event.downcast_ref::<StateChanged<CoinDoor>>() {
      if door.to == CoinDoor::Closed {
        self.end(ctx);
      }
    } else {
      return;
    }
    self.publish(ctx);
  }
}

/// What the running report shows, in the [`MetricsReport`] state
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum MetricsReportView {
  /// A heading, then rows, one of them highlighted
  List {
    heading: String,
    rows: Vec<MetricsReportRow>,
    highlighted: usize,
  },
  /// Asks whether to go ahead with `label`: select does, back doesn't
  Confirm { label: String },
  /// One counter
  Counter(CounterView),
}

impl MetricsReportView {
  /// How many rows a list has
  fn rows(&self) -> usize {
    match self {
      Self::List { rows, .. } => rows.len(),
      _ => 0,
    }
  }
}

/// A row of a list
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MetricsReportRow {
  pub label: String,
  /// A count, or no text
  pub value: String,
  /// It opens something else, so it shows an arrow
  pub opens: bool,
}

impl MetricsReportRow {
  fn opens(label: &str) -> Self {
    Self {
      label: label.into(),
      value: String::new(),
      opens: true,
    }
  }

  fn text(label: &str, value: &str) -> Self {
    Self {
      label: label.into(),
      value: value.into(),
      opens: false,
    }
  }
}

/// One counter: its count and its bars
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CounterView {
  pub label: String,
  /// Which of the admin palette's data hues its category is charted in, from 1 to 8 (`CounterTotal::hue`)
  pub hue: u8,
  /// Since it was last reset, or over all time if it never was
  pub count: u64,
  /// When it was last reset, and its total over all time. None if it never was.
  pub reset: Option<CounterReset>,
  pub bars: MetricBars,
  /// It's asking whether to reset the counter
  pub confirming: bool,
}

/// A counter's bars over a range, and the totals shown with them
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct MetricBars {
  pub range: BarRange,
  /// How much it counted in each bar, oldest first
  pub counts: Vec<u64>,
  /// The bars that start at local midnight, for bars of hours. None for longer bars.
  pub day_starts: Vec<usize>,
  /// Since local midnight
  pub today: u64,
  /// Over the whole range
  pub in_range: u64,
  /// Games played over the range
  pub games: u32,
  /// What it counted in those games
  pub in_games: u64,
  /// How many of those games it counted in
  pub games_counted_in: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CounterReset {
  /// In milliseconds since the Unix epoch
  pub at: u64,
  pub lifetime: u64,
}

/// Where the report is
#[derive(Debug, Clone, PartialEq)]
enum Page {
  Categories {
    highlighted: usize,
  },
  /// The counters in a category, by name. None for counters with no category.
  Counters {
    category: Option<String>,
    highlighted: usize,
    confirming: bool,
  },
  Counter {
    metric: String,
    /// The category it's in, and its row there, to go back to
    category: Option<String>,
    highlighted: usize,
    bars: MetricBars,
    confirming: bool,
  },
  DeadSwitches {
    rows: Vec<MetricsReportRow>,
    highlighted: usize,
  },
}

/// Each category with a counter, in the order totals are sorted. None for counters with no category, which come last.
fn categories(totals: &[CounterTotal]) -> Vec<Option<&str>> {
  let mut categories: Vec<Option<&str>> = Vec::new();
  for counter in totals {
    let category = counter.category.as_deref();
    if !categories.contains(&category) {
      categories.push(category);
    }
  }
  categories
}

fn category_name(category: Option<&str>) -> &str {
  category.unwrap_or("Other")
}

fn in_category<'a>(
  totals: &'a [CounterTotal],
  category: Option<&'a str>,
) -> impl Iterator<Item = &'a CounterTotal> {
  totals
    .iter()
    .filter(move |counter| counter.category.as_deref() == category)
}

/// Shows a counter as reset now
fn reset(counter: &mut CounterTotal) {
  counter.since_reset = 0;
  counter.reset_at = Some(
    SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |since| since.as_millis() as u64),
  );
}

/// A counter's bars over `range`, ending now. No bars if they can't be read.
fn read_bars(metric: &str, range: BarRange, ctx: &SystemContext) -> MetricBars {
  let Ok(mut bars) = ctx.metrics.bars(&[metric], range, false) else {
    return MetricBars {
      range,
      ..MetricBars::default()
    };
  };
  let counter = bars.counters.remove(0);
  let midnight = Local::now()
    .date_naive()
    .and_time(NaiveTime::MIN)
    .and_local_timezone(Local)
    .earliest()
    .map_or(UNIX_EPOCH, SystemTime::from);
  let today = ctx
    .metrics
    .counts_by_hour(metric, midnight)
    .map_or(0, |hours| hours.iter().map(|hour| hour.count).sum());
  MetricBars {
    range,
    in_range: counter.counts.iter().sum(),
    counts: counter.counts,
    day_starts: bars.day_starts,
    today,
    games: bars.games.iter().sum(),
    in_games: counter.counts_in_games.iter().sum(),
    games_counted_in: counter.games_counted_in.iter().sum(),
  }
}

/// The rows of Dead Switches: each switch not hit in the last `configs::DEAD_SWITCH_GAMES` games, worst first
fn dead_switch_rows(ctx: &SystemContext) -> Vec<MetricsReportRow> {
  let needed_games = ctx.config.get(&configs::DEAD_SWITCH_GAMES) as u32;
  let Ok(dead) = dead_switches(&ctx.switches, needed_games, &ctx.metrics) else {
    return vec![MetricsReportRow::text("Metrics couldn't be read", "")];
  };
  if dead.games < dead.needed_games {
    return vec![MetricsReportRow::text(
      &format!("After {} games", dead.needed_games),
      &format!("{} so far", dead.games),
    )];
  }
  if dead.switches.is_empty() {
    return vec![MetricsReportRow::text("All switches hit", "")];
  }
  dead
    .switches
    .iter()
    .map(|switch| MetricsReportRow::text(&switch.name, &dead.games_since_hit_text(switch)))
    .collect()
}

/// The switches not hit in the last `needed_games` games, worst first. A switch marked `infrequently_hit()` is left
/// out. None are looked for until that many games have been played.
pub fn dead_switches(
  switches: &SwitchLookup,
  needed_games: u32,
  metrics: &MetricsCollection,
) -> Result<DeadSwitches, MetricsReadError> {
  let games = metrics.games(UNIX_EPOCH)?.len() as u32;
  let looked_back = games.min(DEAD_SWITCH_MOST_GAMES);
  let mut dead = DeadSwitches {
    needed_games,
    games,
    looked_back,
    switches: Vec::new(),
  };
  if games < needed_games {
    return Ok(dead);
  }

  let switches = switches.regularly_hit();
  let keys: Vec<&str> = switches.iter().map(|(_, key)| *key).collect();
  let found = metrics.games_since_counted(&keys, looked_back)?;
  dead.switches = switches
    .iter()
    .zip(found)
    .filter(|(_, found)| found.games.is_none_or(|games| games >= needed_games))
    .map(|((switch, _), found)| DeadSwitch {
      name: switch.name.to_string(),
      games_since_hit: found.games,
    })
    .collect();
  // not hit in any of the games looked back over sorts first
  dead.switches.sort_by_key(|switch| {
    (
      switch.games_since_hit.map_or(0, |games| u32::MAX - games),
      switch.name.clone(),
    )
  });
  Ok(dead)
}

/// The switches not hit lately, from [`dead_switches`]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeadSwitches {
  /// How many games in a row a switch goes unhit before it's listed
  pub needed_games: u32,
  /// Every game played
  pub games: u32,
  /// How many of the latest games were looked through
  pub looked_back: u32,
  /// Worst first. Empty until `needed_games` have been played.
  pub switches: Vec<DeadSwitch>,
}

impl DeadSwitches {
  /// How long ago a switch was hit, as "35 games", "never", or "500+ games"
  pub fn games_since_hit_text(&self, switch: &DeadSwitch) -> String {
    match switch.games_since_hit {
      Some(games) => format!("{games} games"),
      // with every game looked through, a switch not found in them was never hit in one
      None if self.looked_back == self.games => "never".into(),
      None => format!("{}+ games", self.looked_back),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeadSwitch {
  pub name: String,
  /// Games played since it was last hit. None if it wasn't hit in any of the games looked through.
  pub games_since_hit: Option<u32>,
}

/// Counts from this one on are abbreviated
const ABBREVIATED_FROM: u64 = 100_000;

/// A count short enough for the DMD: with commas between thousands ("18,204"), or from 100,000 on, in thousands or
/// millions like a score ("102k", "1.2M"). The console shows exact counts.
pub(crate) fn count_text(count: u64) -> String {
  let number = count.min(i64::MAX as u64) as i64;
  if count < ABBREVIATED_FROM {
    NumberFormat::Grouped.write(number)
  } else {
    NumberFormat::Abbreviated { length: 4 }.write(number)
  }
}

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::sync::LazyLock;

  use frontbox_core::metrics::MetricsDb;

  use super::*;

  static SLING: LazyLock<SwitchDefinition> =
    LazyLock::new(|| SwitchDefinition::new("sling").build());
  static SPINNER: LazyLock<SwitchDefinition> =
    LazyLock::new(|| SwitchDefinition::new("spinner").build());
  static TILT: LazyLock<SwitchDefinition> =
    LazyLock::new(|| SwitchDefinition::new("tilt").infrequently_hit().build());

  /// A metrics database in a folder of its own, removed afterwards
  struct Db {
    dir: PathBuf,
    db: MetricsDb,
  }

  impl Db {
    fn new(name: &str) -> Self {
      let dir = std::env::temp_dir().join(format!(
        "frontbox-metrics-report-{name}-{}",
        std::process::id()
      ));
      let _ = std::fs::remove_dir_all(&dir);
      let db = MetricsDb::open(&dir.join("metrics.redb")).unwrap();
      Self { dir, db }
    }

    /// Records what `record` does, and waits for it to be written
    async fn record(&self, record: impl FnOnce(&MetricsCollection)) {
      let metrics = MetricsCollection::default();
      metrics.begin_store_task(self.db.clone());
      record(&metrics);
      metrics.close().await;
    }
  }

  impl Drop for Db {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.dir);
    }
  }

  fn pressed(button: MenuButton) -> MenuButtonPressed {
    MenuButtonPressed {
      button,
      repeated: false,
    }
  }

  /// A report that was started, reading from `db`
  fn started(db: Option<&Db>) -> (TestContext, SystemHandle) {
    let mut context = TestContext::default();
    if let Some(db) = db {
      context.base.metrics.read_from(db.db.clone());
    }
    context.base.switches = SwitchLookup::new(
      [&*SLING, &*SPINNER, &*TILT]
        .into_iter()
        .enumerate()
        .map(|(id, definition)| IoAddressed {
          definition,
          assignment: IoAddress::new(0, id as u16),
          id,
        })
        .collect(),
      vec![],
    );
    let handle = context.insert_system(MetricsReportSystem::new());
    let ctx = context.svc_ctx().for_system(handle);
    let mut report = ctx.systems.expect::<MetricsReportSystem>();
    report.on_spawn(&ctx);
    report.start(&context.svc_ctx());
    // the press that started it, which it hears too
    report.on_event(&pressed(MenuButton::Select), &ctx);
    report.on_event(
      &MenuButtonReleased {
        button: MenuButton::Select,
      },
      &ctx,
    );
    drop(report);
    (context, handle)
  }

  #[tokio::test]
  async fn the_press_that_started_it_doesnt_open_a_category() {
    let db = Db::new("start-press");
    some_counts(&db).await;
    // still on the categories after the starting press, as `started` sends it
    let (context, handle) = started(Some(&db));
    let view = press(&context, handle, &[]);
    assert_eq!(labels(&view)[0], ("Ball".into(), "".into()));
  }

  /// Presses each button in turn, and returns what the report shows after
  fn press(
    context: &TestContext,
    handle: SystemHandle,
    buttons: &[MenuButton],
  ) -> Option<MetricsReportView> {
    let ctx = context.svc_ctx().for_system(handle);
    let mut report = ctx.systems.expect::<MetricsReportSystem>();
    for button in buttons {
      report.on_event(&pressed(*button), &ctx);
    }
    report.view()
  }

  fn labels(view: &Option<MetricsReportView>) -> Vec<(String, String)> {
    match view {
      Some(MetricsReportView::List { rows, .. }) => rows
        .iter()
        .map(|row| (row.label.clone(), row.value.clone()))
        .collect(),
      other => panic!("expected a list, showing {other:?}"),
    }
  }

  fn counters() -> (Counter, Counter, Counter) {
    (
      Counter::new("Ball Saves", "")
        .key("ball_saves")
        .category("Ball"),
      Counter::new("Drains", "").key("drains").category("Ball"),
      Counter::new("Games Played", "")
        .key("games_played")
        .category("Games"),
    )
  }

  async fn some_counts(db: &Db) {
    let (saves, drains, games) = counters();
    db.record(|metrics| {
      metrics.add(&saves, 3);
      metrics.add(&drains, 1234);
      metrics.add(&games, 2);
    })
    .await;
  }

  #[tokio::test]
  async fn it_lists_the_categories_then_dead_switches() {
    let db = Db::new("categories");
    some_counts(&db).await;
    let (context, handle) = started(Some(&db));
    let view = press(&context, handle, &[]);
    assert_eq!(
      labels(&view),
      [
        ("Ball".into(), "".into()),
        ("Games".into(), "".into()),
        (DEAD_SWITCHES_LABEL.into(), "".into()),
      ]
    );
  }

  #[tokio::test]
  async fn a_category_lists_its_counters_then_a_reset_for_them_all() {
    let db = Db::new("category");
    some_counts(&db).await;
    let (context, handle) = started(Some(&db));
    let view = press(&context, handle, &[MenuButton::Select]);
    assert_eq!(
      labels(&view),
      [
        ("Ball Saves".into(), "3".into()),
        ("Drains".into(), "1,234".into()),
        ("Reset all Ball".into(), "".into()),
      ]
    );
  }

  #[tokio::test]
  async fn a_counter_shows_its_bars_and_zooms() {
    let db = Db::new("zoom");
    some_counts(&db).await;
    let (context, handle) = started(Some(&db));
    let range = |view: Option<MetricsReportView>| match view {
      Some(MetricsReportView::Counter(counter)) => (counter.bars.range, counter.bars.counts.len()),
      other => panic!("expected a counter, showing {other:?}"),
    };

    let view = press(
      &context,
      handle,
      &[MenuButton::Select, MenuButton::Inc, MenuButton::Select],
    );
    let Some(MetricsReportView::Counter(counter)) = &view else {
      panic!("expected a counter, showing {view:?}");
    };
    assert_eq!(counter.label, "Drains");
    assert_eq!(counter.count, 1234);
    assert_eq!(counter.bars.today, 1234);
    assert_eq!(
      (counter.bars.range, counter.bars.counts.len()),
      (BarRange::ThreeDays, 24)
    );

    assert_eq!(
      range(press(&context, handle, &[MenuButton::Inc])),
      (BarRange::Day, 24)
    );
    assert_eq!(
      range(press(&context, handle, &[MenuButton::Dec, MenuButton::Dec])),
      (BarRange::TwoWeeks, 14)
    );
    assert_eq!(
      range(press(&context, handle, &[MenuButton::Dec])),
      (BarRange::ThirtyDays, 30)
    );
    assert_eq!(
      range(press(&context, handle, &[MenuButton::Dec])),
      (BarRange::NinetyDays, 90)
    );
    assert_eq!(
      range(press(&context, handle, &[MenuButton::Dec])),
      (BarRange::Year, 52)
    );
    // everything was counted just now, so all of it is one bar
    assert_eq!(
      range(press(&context, handle, &[MenuButton::Dec, MenuButton::Dec])),
      (BarRange::All, 1)
    );

    // back to the counter's row in its category
    let view = press(&context, handle, &[MenuButton::Back]);
    assert!(matches!(
      view,
      Some(MetricsReportView::List { highlighted: 1, .. })
    ));
  }

  #[tokio::test]
  async fn select_twice_resets_a_counter_and_back_cancels() {
    let db = Db::new("reset");
    some_counts(&db).await;
    let (context, handle) = started(Some(&db));
    let count = |view: Option<MetricsReportView>| match view {
      Some(MetricsReportView::Counter(counter)) => (counter.count, counter.confirming),
      other => panic!("expected a counter, showing {other:?}"),
    };

    assert_eq!(
      count(press(
        &context,
        handle,
        &[MenuButton::Select, MenuButton::Select]
      )),
      (3, false)
    );
    assert_eq!(
      count(press(&context, handle, &[MenuButton::Select])),
      (3, true)
    );
    assert_eq!(
      count(press(&context, handle, &[MenuButton::Back])),
      (3, false)
    );
    assert_eq!(
      count(press(
        &context,
        handle,
        &[MenuButton::Select, MenuButton::Select]
      )),
      (0, false)
    );

    let view = press(&context, handle, &[MenuButton::Back]);
    assert_eq!(labels(&view)[0], ("Ball Saves".into(), "0".into()));
  }

  #[tokio::test]
  async fn resetting_a_category_asks_first() {
    let db = Db::new("reset-category");
    some_counts(&db).await;
    let (context, handle) = started(Some(&db));
    let view = press(
      &context,
      handle,
      &[
        MenuButton::Select,
        MenuButton::Inc,
        MenuButton::Inc,
        MenuButton::Select,
      ],
    );
    assert_eq!(
      view,
      Some(MetricsReportView::Confirm {
        label: "Reset all Ball".into()
      })
    );
    let view = press(&context, handle, &[MenuButton::Select]);
    assert_eq!(
      labels(&view)[..2],
      [
        ("Ball Saves".into(), "0".into()),
        ("Drains".into(), "0".into())
      ]
    );
  }

  #[tokio::test]
  async fn dead_switches_are_those_unhit_for_enough_games_worst_first() {
    let db = Db::new("not-hit");
    let sling_hits = Counter::new("sling", "")
      .key("switch_hits.sling")
      .category("Switches");
    db.record(|metrics| {
      for _ in 0..20 {
        metrics.begin_game();
        metrics.inc(&sling_hits);
        metrics.end_game();
      }
    })
    .await;
    let (context, handle) = started(Some(&db));
    // after the Switches category
    let view = press(&context, handle, &[MenuButton::Inc, MenuButton::Select]);
    // the tilt is infrequently hit, so it's left out
    assert_eq!(labels(&view), [("spinner".into(), "never".into())]);
  }

  #[tokio::test]
  async fn switches_arent_checked_until_enough_games_are_played() {
    let db = Db::new("not-hit-early");
    db.record(|metrics| {
      metrics.begin_game();
      metrics.end_game();
    })
    .await;
    let (context, handle) = started(Some(&db));
    let view = press(&context, handle, &[MenuButton::Select]);
    assert_eq!(
      labels(&view),
      [("After 20 games".into(), "1 so far".into())]
    );
  }

  #[test]
  fn without_history_it_says_so_and_back_ends_it() {
    let (context, handle) = started(None);
    let view = press(&context, handle, &[]);
    assert_eq!(labels(&view), [("No metrics are kept".into(), "".into())]);
    assert_eq!(press(&context, handle, &[MenuButton::Back]), None);
    assert!(
      !context
        .svc_ctx()
        .for_system(handle)
        .slots
        .holds::<MachineProgram>()
    );
  }

  #[test]
  fn counts_are_grouped_by_thousands_then_abbreviated() {
    assert_eq!(count_text(0), "0");
    assert_eq!(count_text(999), "999");
    assert_eq!(count_text(1000), "1,000");
    assert_eq!(count_text(18204), "18,204");
    assert_eq!(count_text(99_999), "99,999");
    assert_eq!(count_text(102_345), "102k");
    assert_eq!(count_text(1_234_567), "1.2M");
  }
}
