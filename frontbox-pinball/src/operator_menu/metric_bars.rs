//! A counter's hourly counts grouped into bars over a range of time, in the machine's local time

use chrono::{DateTime, Days, NaiveTime, TimeDelta, TimeZone, Timelike};
use frontbox_core::prelude::*;

/// How much time a counter's bars cover. Inc zooms in toward [`Day`](Self::Day), and dec zooms out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum BarRange {
  /// 24 bars of an hour
  Day,
  /// 24 bars of 3 hours
  #[default]
  ThreeDays,
  /// 14 bars of a day
  TwoWeeks,
  /// 30 bars of a day
  ThirtyDays,
}

impl BarRange {
  /// The next shorter range, or this one if it's the shortest
  pub fn zoomed_in(self) -> Self {
    match self {
      Self::Day | Self::ThreeDays => Self::Day,
      Self::TwoWeeks => Self::ThreeDays,
      Self::ThirtyDays => Self::TwoWeeks,
    }
  }

  /// The next longer range, or this one if it's the longest
  pub fn zoomed_out(self) -> Self {
    match self {
      Self::Day => Self::ThreeDays,
      Self::ThreeDays => Self::TwoWeeks,
      Self::TwoWeeks | Self::ThirtyDays => Self::ThirtyDays,
    }
  }

  /// What the range is called on the display
  pub fn label(self) -> &'static str {
    match self {
      Self::Day => "24 hrs",
      Self::ThreeDays => "3 days",
      Self::TwoWeeks => "2 wks",
      Self::ThirtyDays => "30 days",
    }
  }

  pub fn bar_count(self) -> usize {
    match self {
      Self::Day | Self::ThreeDays => 24,
      Self::TwoWeeks => 14,
      Self::ThirtyDays => 30,
    }
  }

  /// Where each bar starts, oldest first, then where the last one ends. The last bar holds `now`. Bars of hours line up
  /// with local midnight, and bars of days start at it.
  pub fn bounds<Tz: TimeZone>(self, now: &DateTime<Tz>) -> Vec<DateTime<Tz>> {
    let count = self.bar_count();
    match self {
      Self::Day | Self::ThreeDays => {
        let hours = if self == Self::Day { 1 } else { 3 };
        let hour_start = now
          .with_minute(0)
          .and_then(|t| t.with_second(0))
          .and_then(|t| t.with_nanosecond(0))
          .unwrap_or_else(|| now.clone());
        let block_start = hour_start - TimeDelta::hours((now.hour() % hours) as i64);
        let end = block_start + TimeDelta::hours(hours as i64);
        (0..=count)
          .rev()
          .map(|bars_back| end.clone() - TimeDelta::hours((bars_back as u32 * hours) as i64))
          .collect()
      }
      Self::TwoWeeks | Self::ThirtyDays => {
        let today = now.date_naive();
        (0..=count)
          .rev()
          .map(|days_back| {
            // the bar after today's ends at tomorrow's midnight
            let day = (today + Days::new(1)) - Days::new(days_back as u64);
            midnight(&now.timezone(), day).unwrap_or_else(|| now.clone())
          })
          .collect()
      }
    }
  }
}

/// A counter's bars over a range, and the totals shown with them
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct MetricBars {
  pub range: BarRange,
  /// How much it counted in each bar, oldest first
  pub counts: Vec<u64>,
  /// The bars that start at local midnight, for bars of hours. None for bars of days.
  pub day_starts: Vec<usize>,
  /// Since local midnight
  pub today: u64,
  /// Over the whole range
  pub in_range: u64,
}

/// Groups `hours` (from `counts_by_hour`, from the first of `bounds` on) into the bars `bounds` mark out. `now` is when
/// the bounds were taken, for "today".
pub fn group<Tz: TimeZone>(
  hours: &[HourCount],
  range: BarRange,
  bounds: &[DateTime<Tz>],
  now: &DateTime<Tz>,
) -> MetricBars {
  let edges: Vec<i64> = bounds.iter().map(|b| b.timestamp_millis()).collect();
  let today_start = midnight(&now.timezone(), now.date_naive())
    .map(|t| t.timestamp_millis())
    .unwrap_or(i64::MIN);

  let mut counts = vec![0; range.bar_count()];
  let mut today = 0;
  for hour in hours {
    let at = hour.hour as i64;
    if at >= today_start {
      today += hour.count;
    }
    // the bar whose start is the last edge at or before the hour
    let bar = edges.partition_point(|&edge| edge <= at);
    if bar >= 1 && bar < edges.len() {
      counts[bar - 1] += hour.count;
    }
  }

  let day_starts = match range {
    BarRange::Day | BarRange::ThreeDays => bounds[..bounds.len() - 1]
      .iter()
      .enumerate()
      .skip(1) // a mark at the left edge would only crowd it
      .filter(|(_, start)| start.hour() == 0)
      .map(|(bar, _)| bar)
      .collect(),
    BarRange::TwoWeeks | BarRange::ThirtyDays => Vec::new(),
  };

  MetricBars {
    range,
    in_range: counts.iter().sum(),
    counts,
    day_starts,
    today,
  }
}

/// The first moment of `day` in `tz`. Where a clock change skips midnight, the earliest time that day.
fn midnight<Tz: TimeZone>(tz: &Tz, day: chrono::NaiveDate) -> Option<DateTime<Tz>> {
  tz.from_local_datetime(&day.and_time(NaiveTime::MIN))
    .earliest()
}

#[cfg(test)]
mod tests {
  use chrono::{FixedOffset, Utc};

  use super::*;

  fn at(text: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(text).unwrap()
  }

  fn hour(time: &DateTime<FixedOffset>, count: u64) -> HourCount {
    HourCount {
      hour: time.with_timezone(&Utc).timestamp_millis() as u64,
      count,
    }
  }

  #[test]
  fn three_days_is_24_bars_of_3_hours_ending_with_the_block_now_is_in() {
    let now = at("2026-12-04T10:20:00-08:00");
    let bounds = BarRange::ThreeDays.bounds(&now);
    assert_eq!(bounds.len(), 25);
    assert_eq!(bounds[24], at("2026-12-04T12:00:00-08:00"));
    assert_eq!(bounds[0], at("2026-12-01T12:00:00-08:00"));
  }

  #[test]
  fn days_start_at_local_midnight() {
    let now = at("2026-12-04T10:20:00-08:00");
    let bounds = BarRange::TwoWeeks.bounds(&now);
    assert_eq!(bounds.len(), 15);
    assert_eq!(bounds[14], at("2026-12-05T00:00:00-08:00"));
    assert_eq!(bounds[13], at("2026-12-04T00:00:00-08:00"));
    assert_eq!(bounds[0], at("2026-11-21T00:00:00-08:00"));
  }

  #[test]
  fn hours_are_grouped_into_their_bars() {
    let now = at("2026-12-04T10:20:00-08:00");
    let range = BarRange::ThreeDays;
    let bounds = range.bounds(&now);
    let hours = [
      hour(&at("2026-12-01T11:00:00-08:00"), 100), // before the first bar
      hour(&at("2026-12-01T12:00:00-08:00"), 1),
      hour(&at("2026-12-01T14:00:00-08:00"), 2),
      hour(&at("2026-12-03T23:00:00-08:00"), 4),
      hour(&at("2026-12-04T00:00:00-08:00"), 8),
      hour(&at("2026-12-04T10:00:00-08:00"), 16),
    ];

    let bars = group(&hours, range, &bounds, &now);
    assert_eq!(bars.counts[0], 3);
    assert_eq!(bars.counts[19], 4); // Dec 3, 21:00 to midnight
    assert_eq!(bars.counts[20], 8);
    assert_eq!(bars.counts[23], 16);
    assert_eq!(bars.in_range, 31);
    assert_eq!(bars.today, 24);
    // the bars starting at midnight on Dec 2, 3 and 4
    assert_eq!(bars.day_starts, [4, 12, 20]);
  }

  #[test]
  fn zooming_stops_at_either_end() {
    assert_eq!(BarRange::Day.zoomed_in(), BarRange::Day);
    assert_eq!(BarRange::ThreeDays.zoomed_in(), BarRange::Day);
    assert_eq!(BarRange::ThreeDays.zoomed_out(), BarRange::TwoWeeks);
    assert_eq!(BarRange::ThirtyDays.zoomed_out(), BarRange::ThirtyDays);
  }
}
