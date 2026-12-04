//! Counters' counts summed into bars over a range of time, in the machine's local time

use chrono::{
  DateTime, Datelike, Days, Months, NaiveDate, NaiveTime, TimeDelta, TimeZone, Timelike,
};

/// How much time a set of bars covers, ending now
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BarRange {
  Day,
  #[default]
  ThreeDays,
  TwoWeeks,
  ThirtyDays,
  NinetyDays,
  Year,
  /// From the first hour any of the counters counted in
  All,
}

impl BarRange {
  /// Every range, shortest first
  pub const RANGES: [BarRange; 7] = [
    Self::Day,
    Self::ThreeDays,
    Self::TwoWeeks,
    Self::ThirtyDays,
    Self::NinetyDays,
    Self::Year,
    Self::All,
  ];

  /// The next shorter range, or this one if it's the shortest
  pub fn zoomed_in(self) -> Self {
    let index = self.index();
    Self::RANGES[index.saturating_sub(1)]
  }

  /// The next longer range, or this one if it's the longest
  pub fn zoomed_out(self) -> Self {
    let index = self.index();
    Self::RANGES[(index + 1).min(Self::RANGES.len() - 1)]
  }

  /// What the range is called on a small display: "24h", "3d", "2w", and so on
  pub fn label(self) -> &'static str {
    match self {
      Self::Day => "24h",
      Self::ThreeDays => "3d",
      Self::TwoWeeks => "2w",
      Self::ThirtyDays => "30d",
      Self::NinetyDays => "90d",
      Self::Year => "1y",
      Self::All => "All",
    }
  }

  fn index(self) -> usize {
    Self::RANGES
      .iter()
      .position(|&range| range == self)
      .unwrap_or(0)
  }

  /// How wide its bars are, and how many. `fine` is for a large chart: more bars, each narrower. `None` for
  /// [`All`](Self::All), which depends on how far back the counts go.
  fn layout(self, fine: bool) -> Option<(BarWidth, u32)> {
    Some(match (self, fine) {
      (Self::Day, _) => (BarWidth::Hour, 24),
      (Self::ThreeDays, false) => (BarWidth::ThreeHours, 24),
      (Self::ThreeDays, true) => (BarWidth::Hour, 72),
      (Self::TwoWeeks, false) => (BarWidth::Day, 14),
      (Self::TwoWeeks, true) => (BarWidth::ThreeHours, 112),
      (Self::ThirtyDays, false) => (BarWidth::Day, 30),
      (Self::ThirtyDays, true) => (BarWidth::ThreeHours, 240),
      (Self::NinetyDays, _) => (BarWidth::Day, 90),
      (Self::Year, false) => (BarWidth::Week, 52),
      (Self::Year, true) => (BarWidth::Day, 365),
      (Self::All, _) => return None,
    })
  }
}

/// How much time one bar covers. Bars of hours line up with local midnight, and longer bars start at it: a week on
/// Monday, a month on the 1st, a year on January 1st.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BarWidth {
  Hour,
  ThreeHours,
  Day,
  Week,
  Month,
  Year,
}

impl BarWidth {
  /// Narrowest first, the order [`BarRange::All`] tries them in
  const WIDTHS: [BarWidth; 6] = [
    Self::Hour,
    Self::ThreeHours,
    Self::Day,
    Self::Week,
    Self::Month,
    Self::Year,
  ];

  /// The start of the bar `time` is in
  fn start_of<Tz: TimeZone>(self, time: &DateTime<Tz>) -> DateTime<Tz> {
    let tz = time.timezone();
    let date = time.date_naive();
    let start = match self {
      Self::Hour | Self::ThreeHours => {
        let hour_start = time
          .with_minute(0)
          .and_then(|t| t.with_second(0))
          .and_then(|t| t.with_nanosecond(0));
        hour_start.map(|start| start - TimeDelta::hours((time.hour() % self.hours()) as i64))
      }
      Self::Day => midnight(&tz, date),
      Self::Week => midnight(
        &tz,
        date - Days::new(date.weekday().num_days_from_monday() as u64),
      ),
      Self::Month => date.with_day(1).and_then(|day| midnight(&tz, day)),
      Self::Year => NaiveDate::from_ymd_opt(date.year(), 1, 1).and_then(|day| midnight(&tz, day)),
    };
    start.unwrap_or_else(|| time.clone())
  }

  /// The start of the bar `bars` after the one starting at `start`, or before it for a negative count
  fn step<Tz: TimeZone>(self, start: &DateTime<Tz>, bars: i64) -> DateTime<Tz> {
    let tz = start.timezone();
    let date = start.date_naive();
    let months = |months: i64| {
      let stepped = if months >= 0 {
        date.checked_add_months(Months::new(months as u32))
      } else {
        date.checked_sub_months(Months::new(-months as u32))
      };
      stepped.and_then(|day| midnight(&tz, day))
    };
    let stepped = match self {
      Self::Hour | Self::ThreeHours => {
        Some(start.clone() + TimeDelta::hours(bars * self.hours() as i64))
      }
      Self::Day => date
        .checked_add_signed(TimeDelta::days(bars))
        .and_then(|day| midnight(&tz, day)),
      Self::Week => date
        .checked_add_signed(TimeDelta::days(bars * 7))
        .and_then(|day| midnight(&tz, day)),
      Self::Month => months(bars),
      Self::Year => months(bars * 12),
    };
    stepped.unwrap_or_else(|| start.clone())
  }

  /// How many bars it takes to cover from the one `from` is in to the one `to` is in
  fn bars_covering<Tz: TimeZone>(self, from: &DateTime<Tz>, to: &DateTime<Tz>) -> i64 {
    let (from, to) = (self.start_of(from), self.start_of(to));
    let (from_date, to_date) = (from.date_naive(), to.date_naive());
    let months = |date: NaiveDate| date.year() as i64 * 12 + date.month0() as i64;
    let between = match self {
      Self::Hour | Self::ThreeHours => (to - from).num_hours() / self.hours() as i64,
      Self::Day => (to_date - from_date).num_days(),
      Self::Week => (to_date - from_date).num_days() / 7,
      Self::Month => months(to_date) - months(from_date),
      Self::Year => (to_date.year() - from_date.year()) as i64,
    };
    between + 1
  }

  fn hours(self) -> u32 {
    match self {
      Self::ThreeHours => 3,
      _ => 1,
    }
  }
}

/// Counters' counts summed into bars, and the games played in each bar
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Bars {
  pub range: BarRange,
  pub width: BarWidth,
  /// Where each bar starts, oldest first, then where the last one ends, in milliseconds since the Unix epoch. The last
  /// bar holds now.
  #[cfg_attr(feature = "ts", ts(type = "Array<number>"))]
  pub edges: Vec<u64>,
  /// The bars that start at local midnight, other than the first, for bars of hours. Empty for longer bars.
  pub day_starts: Vec<usize>,
  /// How many games started in each bar and have ended
  pub games: Vec<u32>,
  /// One for each counter asked for, in the same order
  pub counters: Vec<CounterBars>,
}

/// A counter's counts in each bar
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CounterBars {
  pub metric: String,
  /// Everything it counted in the bar, in a game or not
  #[cfg_attr(feature = "ts", ts(type = "Array<number>"))]
  pub counts: Vec<u64>,
  /// What it counted in the games that started in the bar
  #[cfg_attr(feature = "ts", ts(type = "Array<number>"))]
  pub counts_in_games: Vec<u64>,
  /// How many of the games that started in the bar it counted in at least once
  pub games_counted_in: Vec<u32>,
}

impl CounterBars {
  pub(crate) fn empty(metric: &str, bars: usize) -> Self {
    Self {
      metric: metric.to_string(),
      counts: vec![0; bars],
      counts_in_games: vec![0; bars],
      games_counted_in: vec![0; bars],
    }
  }
}

/// The most bars [`BarRange::All`] is split into: few enough for a small chart, or more for a large one
const ALL_MOST_BARS: i64 = 60;
const ALL_MOST_FINE_BARS: i64 = 400;

/// The bars `range` is split into, ending with the one `now` is in: their width, and where each starts, then where
/// the last ends. `first` is the first time anything was counted, for [`BarRange::All`].
pub(crate) fn edges<Tz: TimeZone>(
  range: BarRange,
  fine: bool,
  now: &DateTime<Tz>,
  first: Option<DateTime<Tz>>,
) -> (BarWidth, Vec<DateTime<Tz>>) {
  let (width, count) = range.layout(fine).unwrap_or_else(|| {
    let first = first.unwrap_or_else(|| now.clone());
    let most = if fine {
      ALL_MOST_FINE_BARS
    } else {
      ALL_MOST_BARS
    };
    // the narrowest bars that fit, or years however many it takes
    let (width, count) = BarWidth::WIDTHS
      .iter()
      .map(|&width| (width, width.bars_covering(&first, now)))
      .find(|&(_, count)| count <= most)
      .unwrap_or_else(|| (BarWidth::Year, BarWidth::Year.bars_covering(&first, now)));
    (width, count.max(1) as u32)
  });
  let end = width.step(&width.start_of(now), 1);
  let edges = (0..=count as i64)
    .rev()
    .map(|bars_back| width.step(&end, -bars_back))
    .collect();
  (width, edges)
}

/// The bars that start at local midnight, other than the first, for bars of hours
pub(crate) fn day_starts<Tz: TimeZone>(width: BarWidth, edges: &[DateTime<Tz>]) -> Vec<usize> {
  match width {
    BarWidth::Hour | BarWidth::ThreeHours => edges[..edges.len() - 1]
      .iter()
      .enumerate()
      .skip(1) // a mark at the left edge would only crowd it
      .filter(|(_, start)| start.hour() == 0)
      .map(|(bar, _)| bar)
      .collect(),
    _ => Vec::new(),
  }
}

/// The first moment of `day` in `tz`. Where a clock change skips midnight, the earliest time that day.
pub(crate) fn midnight<Tz: TimeZone>(tz: &Tz, day: NaiveDate) -> Option<DateTime<Tz>> {
  tz.from_local_datetime(&day.and_time(NaiveTime::MIN))
    .earliest()
}

#[cfg(test)]
mod tests {
  use chrono::FixedOffset;

  use super::*;

  fn at(text: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(text).unwrap()
  }

  #[test]
  fn three_days_is_24_bars_of_3_hours_ending_with_the_block_now_is_in() {
    let now = at("2026-12-04T10:20:00-08:00");
    let (width, bounds) = edges(BarRange::ThreeDays, false, &now, None);
    assert_eq!(width, BarWidth::ThreeHours);
    assert_eq!(bounds.len(), 25);
    assert_eq!(bounds[24], at("2026-12-04T12:00:00-08:00"));
    assert_eq!(bounds[0], at("2026-12-01T12:00:00-08:00"));
  }

  #[test]
  fn fine_bars_are_narrower() {
    let now = at("2026-12-04T10:20:00-08:00");
    let (width, bounds) = edges(BarRange::ThreeDays, true, &now, None);
    assert_eq!(width, BarWidth::Hour);
    assert_eq!(bounds.len(), 73);
    assert_eq!(bounds[72], at("2026-12-04T11:00:00-08:00"));
  }

  #[test]
  fn days_start_at_local_midnight() {
    let now = at("2026-12-04T10:20:00-08:00");
    let (_, bounds) = edges(BarRange::TwoWeeks, false, &now, None);
    assert_eq!(bounds.len(), 15);
    assert_eq!(bounds[14], at("2026-12-05T00:00:00-08:00"));
    assert_eq!(bounds[13], at("2026-12-04T00:00:00-08:00"));
    assert_eq!(bounds[0], at("2026-11-21T00:00:00-08:00"));
  }

  #[test]
  fn weeks_start_on_monday() {
    // a Friday
    let now = at("2026-12-04T10:20:00-08:00");
    let (width, bounds) = edges(BarRange::Year, false, &now, None);
    assert_eq!(width, BarWidth::Week);
    assert_eq!(bounds.len(), 53);
    assert_eq!(bounds[51], at("2026-11-30T00:00:00-08:00"));
    assert_eq!(bounds[52], at("2026-12-07T00:00:00-08:00"));
  }

  #[test]
  fn all_takes_the_narrowest_bars_that_fit() {
    let now = at("2026-12-04T10:20:00-08:00");
    let (width, bounds) = edges(
      BarRange::All,
      false,
      &now,
      Some(at("2026-12-03T22:10:00-08:00")),
    );
    assert_eq!(width, BarWidth::Hour);
    assert_eq!(bounds[0], at("2026-12-03T22:00:00-08:00"));
    assert_eq!(bounds.len(), 14);

    let (width, bounds) = edges(
      BarRange::All,
      false,
      &now,
      Some(at("2026-03-15T09:00:00-08:00")),
    );
    assert_eq!(width, BarWidth::Week);
    assert_eq!(bounds[0], at("2026-03-09T00:00:00-08:00"));

    // a clock that was set to 2000 for a while
    let (width, bounds) = edges(
      BarRange::All,
      false,
      &now,
      Some(at("2000-01-01T00:00:00-08:00")),
    );
    assert_eq!(width, BarWidth::Year);
    assert_eq!(bounds[0], at("2000-01-01T00:00:00-08:00"));
    assert_eq!(bounds.len(), 28);
  }

  #[test]
  fn midnights_are_marked_in_bars_of_hours() {
    let now = at("2026-12-04T10:20:00-08:00");
    let (width, bounds) = edges(BarRange::ThreeDays, false, &now, None);
    // the bars starting at midnight on Dec 2, 3 and 4
    assert_eq!(day_starts(width, &bounds), [4, 12, 20]);
    let (width, bounds) = edges(BarRange::TwoWeeks, false, &now, None);
    assert!(day_starts(width, &bounds).is_empty());
  }

  #[test]
  fn zooming_stops_at_either_end() {
    assert_eq!(BarRange::Day.zoomed_in(), BarRange::Day);
    assert_eq!(BarRange::ThreeDays.zoomed_in(), BarRange::Day);
    assert_eq!(BarRange::ThreeDays.zoomed_out(), BarRange::TwoWeeks);
    assert_eq!(BarRange::Year.zoomed_out(), BarRange::All);
    assert_eq!(BarRange::All.zoomed_out(), BarRange::All);
  }
}
