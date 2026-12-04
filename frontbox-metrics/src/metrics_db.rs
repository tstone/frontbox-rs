use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, TimeZone};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};

use crate::bars::{self, BarRange, Bars, CounterBars};
use crate::hues;
use crate::{MetricKind, MetricsBatch, MetricsReset, MetricsStore, StoreResult};

/// The version of the tables below. Bump it when they change, and convert older files in [`MetricsDb::open`].
const SCHEMA_VERSION: u64 = 1;

const HOUR_MS: u64 = 60 * 60 * 1000;

/// `"version"`: the schema version. `"next_sample"`: the sequence number the next sample is stored under.
/// `"written_at"`: when the last batch was written, by the machine's clock.
const META: TableDefinition<&str, u64> = TableDefinition::new("meta");
/// metric → (label, description, category, kind, sample type)
const DEFINITIONS: TableDefinition<&str, (&str, &str, Option<&str>, &str, Option<&str>)> =
  TableDefinition::new("definitions");
/// metric → everything it has counted
const TOTALS: TableDefinition<&str, u64> = TableDefinition::new("totals");
/// metric → (when it was last reset, its total then)
const RESETS: TableDefinition<&str, (u64, u64)> = TableDefinition::new("resets");
/// (metric, start of the hour) → how much it counted in that hour
const COUNTS_BY_HOUR: TableDefinition<(&str, u64), u64> = TableDefinition::new("counts_by_hour");
/// (game, metric) → how much it counted in that game
const COUNTS_BY_GAME: TableDefinition<(u64, &str), u64> = TableDefinition::new("counts_by_game");
/// game → (started at, ended at, player count)
const GAMES: TableDefinition<u64, (u64, u64, u8)> = TableDefinition::new("games");
/// (metric, recorded at, sequence number) → (value, game, player)
const SAMPLES: TableDefinition<(&str, u64, u64), (f64, Option<u64>, Option<u8>)> =
  TableDefinition::new("samples");

/// The metrics database: written by the machine as it flushes, and read by anything that wants its history.
///
/// It's a single [redb](https://www.redb.org) file. Only one process can open it, and only once: clones of a
/// `MetricsDb` share the open file, so a reader sees each flush as soon as it's committed. Times are stored as
/// milliseconds since the Unix epoch, and counts by the UTC hour.
///
/// Queries block, so call them from `tokio::task::spawn_blocking` or a thread of their own, never from the run loop.
#[derive(Clone)]
pub struct MetricsDb {
  db: Arc<Database>,
}

impl MetricsDb {
  /// Opens the database file at `path`, creating it, its folder and its tables if missing
  pub fn open(path: &Path) -> StoreResult<Self> {
    if path.is_dir() {
      return Err(
        format!(
          "{} is a folder of metrics from before Frontbox stored them in one file. Import it with \
          frontbox-metrics-import, or set `BootConfig::metrics_path` to a file",
          path.display()
        )
        .into(),
      );
    }
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
      std::fs::create_dir_all(dir)?;
    }

    let db = Database::create(path)?;
    let tx = db.begin_write()?;
    {
      let mut meta = tx.open_table(META)?;
      let version = meta.get("version")?.map(|v| v.value());
      match version {
        None => {
          meta.insert("version", SCHEMA_VERSION)?;
        }
        Some(version) if version > SCHEMA_VERSION => {
          return Err(format!(
            "{} was written by a newer Frontbox (metrics version {version}, this one reads {SCHEMA_VERSION})",
            path.display()
          )
          .into());
        }
        Some(_) => {}
      }
      // a read can only open a table that exists
      tx.open_table(DEFINITIONS)?;
      tx.open_table(TOTALS)?;
      tx.open_table(RESETS)?;
      tx.open_table(COUNTS_BY_HOUR)?;
      tx.open_table(COUNTS_BY_GAME)?;
      tx.open_table(GAMES)?;
      tx.open_table(SAMPLES)?;
    }
    tx.commit()?;
    Ok(Self { db: Arc::new(db) })
  }

  /// Every counter's total over all time and since its last reset, sorted by category and label. Uncategorized
  /// counters come last.
  pub fn totals(&self) -> StoreResult<Vec<CounterTotal>> {
    let tx = self.db.begin_read()?;
    let definitions = tx.open_table(DEFINITIONS)?;
    let totals = tx.open_table(TOTALS)?;
    let resets = tx.open_table(RESETS)?;

    let mut counters = Vec::new();
    for entry in definitions.iter()? {
      let (key, definition) = entry?;
      let (label, desc, category, kind, _) = definition.value();
      if kind != COUNTER {
        continue;
      }
      let metric = key.value();
      let total = totals.get(metric)?.map(|t| t.value()).unwrap_or(0);
      let reset = resets.get(metric)?.map(|r| r.value());
      counters.push(CounterTotal {
        metric: metric.to_string(),
        label: label.to_string(),
        desc: desc.to_string(),
        category: category.map(str::to_string),
        total,
        since_reset: reset.map_or(total, |(_, at_reset)| total.saturating_sub(at_reset)),
        reset_at: reset.map(|(at, _)| at),
        hue: 0,
      });
    }
    counters.sort_by(|a, b| {
      (a.category.is_none(), &a.category, &a.label).cmp(&(
        b.category.is_none(),
        &b.category,
        &b.label,
      ))
    });
    let categories: Vec<Option<&str>> = counters.iter().map(|c| c.category.as_deref()).collect();
    let hues = hues::category_hues(&categories);
    for (counter, hue) in counters.iter_mut().zip(hues) {
      counter.hue = hue;
    }
    Ok(counters)
  }

  /// How much a counter counted in each hour from `since` until now. Hours it counted nothing in are left out.
  pub fn counts_by_hour(&self, metric: &str, since: SystemTime) -> StoreResult<Vec<HourCount>> {
    let tx = self.db.begin_read()?;
    let table = tx.open_table(COUNTS_BY_HOUR)?;
    let mut hours = Vec::new();
    for entry in table.range((metric, hour_of(millis(since)))..=(metric, u64::MAX))? {
      let (key, count) = entry?;
      hours.push(HourCount {
        hour: key.value().1,
        count: count.value(),
      });
    }
    Ok(hours)
  }

  /// Every value of a sample recorded from `since` until now, oldest first
  pub fn samples(&self, metric: &str, since: SystemTime) -> StoreResult<Vec<StoredSample>> {
    let tx = self.db.begin_read()?;
    let table = tx.open_table(SAMPLES)?;
    let mut samples = Vec::new();
    for entry in table.range((metric, millis(since), 0)..=(metric, u64::MAX, u64::MAX))? {
      let (key, value) = entry?;
      let (value, game, player) = value.value();
      samples.push(StoredSample {
        value,
        game,
        player,
        recorded_at: key.value().1,
      });
    }
    Ok(samples)
  }

  /// Every game that started from `since` until now and has ended, oldest first
  pub fn games(&self, since: SystemTime) -> StoreResult<Vec<StoredGame>> {
    let tx = self.db.begin_read()?;
    let table = tx.open_table(GAMES)?;
    let mut games = Vec::new();
    for entry in table.range(millis(since)..)? {
      let (id, game) = entry?;
      let (started_at, ended_at, player_count) = game.value();
      games.push(StoredGame {
        id: id.value(),
        started_at,
        ended_at,
        player_count,
      });
    }
    Ok(games)
  }

  /// When the last batch was written, by the machine's clock then, in milliseconds since the Unix epoch. For a database
  /// from before this was kept, when the last game ended. `None` for one with nothing written.
  ///
  /// A clock earlier than this has gone back: a board with no clock that keeps time while it's off boots at about the
  /// time it shut down.
  pub fn last_written(&self) -> StoreResult<Option<u64>> {
    let tx = self.db.begin_read()?;
    if let Some(written) = tx.open_table(META)?.get("written_at")? {
      return Ok(Some(written.value()));
    }
    let games = tx.open_table(GAMES)?;
    let last_game = games.iter()?.next_back().transpose()?;
    Ok(last_game.map(|(_, game)| game.value().1))
  }

  /// For each of `metrics`, how many games have ended since the last one it counted in, looking back over the last
  /// `within` games. For finding switches nothing hits any more. A metric is given even if it has never counted (a
  /// switch that has never closed isn't in the database at all), so pass every switch's key.
  pub fn games_since_counted(
    &self,
    metrics: &[&str],
    within: u32,
  ) -> StoreResult<Vec<GamesSinceCounted>> {
    let tx = self.db.begin_read()?;
    let games = tx.open_table(GAMES)?;
    let counts = tx.open_table(COUNTS_BY_GAME)?;

    let mut found: BTreeMap<&str, u32> = BTreeMap::new();
    let wanted: HashSet<&str> = metrics.iter().copied().collect();
    for (games_since, entry) in games.iter()?.rev().take(within as usize).enumerate() {
      let game = entry?.0.value();
      for entry in counts.range((game, "")..(game + 1, ""))? {
        let (key, _) = entry?;
        let metric = key.value().1;
        if let Some(&metric) = wanted.get(metric) {
          found.entry(metric).or_insert(games_since as u32);
        }
      }
      if found.len() == wanted.len() {
        break;
      }
    }

    Ok(
      metrics
        .iter()
        .map(|metric| GamesSinceCounted {
          metric: metric.to_string(),
          games: found.get(metric).copied(),
        })
        .collect(),
    )
  }

  /// Each of `metrics` summed into bars over `range`, ending now in the machine's local time, with the games that
  /// started in each. `fine` is for a large chart: more bars, each narrower.
  pub fn bars(&self, metrics: &[&str], range: BarRange, fine: bool) -> StoreResult<Bars> {
    self.bars_at(metrics, range, fine, &Local::now())
  }

  /// [`bars`](Self::bars) for the same length of time just before: the range that ends where the one ending now
  /// starts, to compare with. [`BarRange::All`] has nothing before it, so it's the same as `bars`.
  pub fn previous_bars(&self, metrics: &[&str], range: BarRange, fine: bool) -> StoreResult<Bars> {
    let now = Local::now();
    if range == BarRange::All {
      return self.bars_at(metrics, range, fine, &now);
    }
    let (_, current) = bars::edges(range, fine, &now, None);
    let before = current[0].clone() - chrono::TimeDelta::milliseconds(1);
    self.bars_at(metrics, range, fine, &before)
  }

  /// [`bars`](Self::bars), ending at `now`
  pub fn bars_at<Tz: TimeZone>(
    &self,
    metrics: &[&str],
    range: BarRange,
    fine: bool,
    now: &DateTime<Tz>,
  ) -> StoreResult<Bars> {
    let tx = self.db.begin_read()?;
    let by_hour = tx.open_table(COUNTS_BY_HOUR)?;
    let by_game = tx.open_table(COUNTS_BY_GAME)?;
    let games_table = tx.open_table(GAMES)?;

    let first = if range == BarRange::All {
      let mut first: Option<u64> = None;
      for metric in metrics {
        if let Some(entry) = by_hour.range((*metric, 0)..=(*metric, u64::MAX))?.next() {
          let hour = entry?.0.value().1;
          first = Some(first.map_or(hour, |first| first.min(hour)));
        }
      }
      first.and_then(|ms| now.timezone().timestamp_millis_opt(ms as i64).single())
    } else {
      None
    };

    let (width, bounds) = bars::edges(range, fine, now, first);
    let day_starts = bars::day_starts(width, &bounds);
    let edges: Vec<u64> = bounds
      .iter()
      .map(|edge| edge.timestamp_millis().max(0) as u64)
      .collect();
    let bar_count = edges.len() - 1;
    let (start, end) = (edges[0], edges[bar_count]);
    // the bar whose start is the last edge at or before `at`
    let bar_of = |at: u64| {
      let bar = edges.partition_point(|&edge| edge <= at);
      (bar >= 1 && bar <= bar_count).then(|| bar - 1)
    };

    let mut counters: Vec<CounterBars> = metrics
      .iter()
      .map(|metric| CounterBars::empty(metric, bar_count))
      .collect();
    for (counter, metric) in counters.iter_mut().zip(metrics) {
      for entry in by_hour.range((*metric, hour_of(start))..(*metric, end))? {
        let (key, count) = entry?;
        if let Some(bar) = bar_of(key.value().1) {
          counter.counts[bar] += count.value();
        }
      }
    }

    let index: HashMap<&str, usize> = metrics
      .iter()
      .enumerate()
      .map(|(index, metric)| (*metric, index))
      .collect();
    let mut games = vec![0; bar_count];
    for entry in games_table.range(start..end)? {
      let (id, game) = entry?;
      let id = id.value();
      let Some(bar) = bar_of(game.value().0) else {
        continue;
      };
      games[bar] += 1;
      for entry in by_game.range((id, "")..(id + 1, ""))? {
        let (key, count) = entry?;
        if let Some(&counter) = index.get(key.value().1) {
          let count = count.value();
          counters[counter].counts_in_games[bar] += count;
          if count > 0 {
            counters[counter].games_counted_in[bar] += 1;
          }
        }
      }
    }

    Ok(Bars {
      range,
      width,
      edges,
      day_starts,
      games,
      counters,
    })
  }
}

impl MetricsStore for MetricsDb {
  fn write(&mut self, batch: &MetricsBatch) -> StoreResult<()> {
    let tx = self.db.begin_write()?;
    {
      let mut definitions = tx.open_table(DEFINITIONS)?;
      for definition in &batch.definitions {
        let (kind, sample_type) = match definition.kind {
          MetricKind::Counter => (COUNTER, None),
          MetricKind::Sample { type_name } => (SAMPLE, Some(type_name)),
        };
        definitions.insert(
          definition.key,
          (
            definition.label,
            definition.desc,
            definition.category,
            kind,
            sample_type,
          ),
        )?;
      }

      let mut games = tx.open_table(GAMES)?;
      for game in &batch.games {
        games.insert(
          game.id.0,
          (
            millis(game.started_at),
            millis(game.ended_at),
            game.player_count,
          ),
        )?;
      }

      let mut totals = tx.open_table(TOTALS)?;
      let mut by_hour = tx.open_table(COUNTS_BY_HOUR)?;
      let mut by_game = tx.open_table(COUNTS_BY_GAME)?;
      let hour = hour_of(millis(batch.taken_at));
      for delta in &batch.counts {
        add(&mut totals, delta.metric, delta.count)?;
        add(&mut by_hour, (delta.metric, hour), delta.count)?;
        if let Some(game) = delta.game {
          add(&mut by_game, (game.0, delta.metric), delta.count)?;
        }
      }

      let mut meta = tx.open_table(META)?;
      let mut samples = tx.open_table(SAMPLES)?;
      let mut sequence = meta.get("next_sample")?.map(|n| n.value()).unwrap_or(0);
      for sample in &batch.samples {
        samples.insert(
          (sample.metric, millis(sample.recorded_at), sequence),
          (sample.value, sample.game.map(|game| game.0), sample.player),
        )?;
        sequence += 1;
      }
      meta.insert("next_sample", sequence)?;
      meta.insert("written_at", millis(batch.taken_at))?;

      let mut resets = tx.open_table(RESETS)?;
      let taken_at = millis(batch.taken_at);
      for reset in &batch.resets {
        let metrics = match reset {
          MetricsReset::Counter(metric) => vec![metric.clone()],
          MetricsReset::Category(category) => {
            let mut metrics = Vec::new();
            for entry in definitions.iter()? {
              let (key, definition) = entry?;
              let (_, _, in_category, kind, _) = definition.value();
              if kind == COUNTER && in_category == Some(category.as_str()) {
                metrics.push(key.value().to_string());
              }
            }
            metrics
          }
        };
        for metric in metrics {
          let total = totals.get(metric.as_str())?.map(|t| t.value()).unwrap_or(0);
          resets.insert(metric.as_str(), (taken_at, total))?;
        }
      }
    }
    tx.commit()?;
    Ok(())
  }
}

/// A counter and everything it has counted
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CounterTotal {
  pub metric: String,
  pub label: String,
  pub desc: String,
  pub category: Option<String>,
  /// Over all time
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub total: u64,
  /// Since it was last reset. The same as `total` if it never was.
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub since_reset: u64,
  /// When it was last reset, in milliseconds since the Unix epoch
  #[cfg_attr(feature = "ts", ts(type = "number | null"))]
  pub reset_at: Option<u64>,
  /// Which of the admin palette's data hues its category is charted in, from 1 to 8 (`doc/admin-colors.md`)
  pub hue: u8,
}

/// How much a counter counted in an hour
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HourCount {
  /// The start of the hour, in milliseconds since the Unix epoch
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub hour: u64,
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub count: u64,
}

/// A value of a sample, read back
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StoredSample {
  pub value: f64,
  /// The game it was recorded in
  #[cfg_attr(feature = "ts", ts(type = "number | null"))]
  pub game: Option<u64>,
  /// The player it was recorded for, counting from 0
  pub player: Option<u8>,
  /// In milliseconds since the Unix epoch
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub recorded_at: u64,
}

/// A game, read back. Times are in milliseconds since the Unix epoch.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StoredGame {
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub id: u64,
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub started_at: u64,
  #[cfg_attr(feature = "ts", ts(type = "number"))]
  pub ended_at: u64,
  pub player_count: u8,
}

/// How many games have ended since a metric last counted in one
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GamesSinceCounted {
  pub metric: String,
  /// 0 when it counted in the latest game. None when it didn't count in any of the games looked at.
  pub games: Option<u32>,
}

const COUNTER: &str = "counter";
const SAMPLE: &str = "sample";

/// Adds to the count stored under `key`
fn add<'k, K: redb::Key + 'static>(
  table: &mut redb::Table<K, u64>,
  key: K::SelfType<'k>,
  count: u64,
) -> StoreResult<()>
where
  K::SelfType<'k>: Clone,
{
  let before = table.get(key.clone())?.map(|c| c.value()).unwrap_or(0);
  table.insert(key, before + count)?;
  Ok(())
}

/// Milliseconds since the Unix epoch. A time before it (a clock that was never set) is stored as 0.
pub(crate) fn millis(time: SystemTime) -> u64 {
  time
    .duration_since(UNIX_EPOCH)
    .map(|since| since.as_millis() as u64)
    .unwrap_or(0)
}

/// The start of the UTC hour a time is in
fn hour_of(millis: u64) -> u64 {
  millis - millis % HOUR_MS
}

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::time::Duration;

  use super::*;
  use crate::{Counter, MetricsCollection, Sample};

  #[tokio::test]
  async fn flushes_are_kept_across_reopening() {
    let dir = TempDir::new("reopen");

    let hits = Counter::new("hits", "Times hit").category("Switches");
    let score = Sample::<u32>::new("score", "");
    let metrics = MetricsCollection::default();
    metrics.begin_store_task(MetricsDb::open(&dir.file()).unwrap());

    metrics.add(&hits, 2);
    metrics.begin_game();
    metrics.set_player(1);
    metrics.inc(&hits);
    metrics.flush(); // as at a turn's end
    metrics.record(&score, 500);
    metrics.end_game();
    metrics.inc(&hits);
    metrics.close().await; // the store task has dropped its handle, and with it the file

    let store = MetricsDb::open(&dir.file()).unwrap();
    let totals = store.totals().unwrap();
    assert_eq!(totals.len(), 1);
    assert_eq!(totals[0].total, 4);
    assert_eq!(totals[0].category.as_deref(), Some("Switches"));

    let games = store.games(UNIX_EPOCH).unwrap();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].player_count, 2);

    let samples = store.samples("score", UNIX_EPOCH).unwrap();
    assert_eq!(samples.len(), 1);
    assert_eq!(
      (samples[0].value, samples[0].game, samples[0].player),
      (500.0, Some(games[0].id), Some(1))
    );

    let in_game = store.games_since_counted(&["hits"], 10).unwrap();
    assert_eq!(in_game[0].games, Some(0));
  }

  #[test]
  fn a_redeclared_metric_replaces_its_definition() {
    let dir = TempDir::new("redeclare");
    let mut store = MetricsDb::open(&dir.file()).unwrap();

    let before = MetricsCollection::default();
    before.inc(&Counter::new("Drains", "old"));
    store.write(&before.take_batch()).unwrap();
    let after = MetricsCollection::default(); // as on the next boot
    after.inc(&Counter::new("Drains", "new"));
    store.write(&after.take_batch()).unwrap();

    let totals = store.totals().unwrap();
    assert_eq!(totals[0].desc, "new");
    assert_eq!(totals[0].total, 2);
  }

  #[test]
  fn totals_sum_every_flush_of_each_counter() {
    let dir = TempDir::new("totals");
    let mut store = MetricsDb::open(&dir.file()).unwrap();

    let sling = Counter::new("left_sling", "")
      .key("switch_hits.left_sling")
      .category("Switches");
    let saves = Counter::new("Ball Saves", "Drains saved");
    let unused = Counter::new("Tilts", "").category("Games");
    let metrics = MetricsCollection::default();
    metrics.add(&sling, 3);
    metrics.inc(&saves);
    metrics.add(&unused, 0); // defined, never counted
    metrics.record(&Sample::<u32>::new("score", ""), 10); // samples have no total
    store.write(&metrics.take_batch()).unwrap();
    metrics.add(&sling, 2);
    store.write(&metrics.take_batch()).unwrap();

    let totals: Vec<_> = store
      .totals()
      .unwrap()
      .into_iter()
      .map(|t| (t.metric, t.category, t.total))
      .collect();
    assert_eq!(
      totals,
      vec![
        ("Tilts".into(), Some("Games".into()), 0),
        ("switch_hits.left_sling".into(), Some("Switches".into()), 5),
        ("Ball Saves".into(), None, 1),
      ]
    );
  }

  #[test]
  fn a_clone_sees_writes_through_another() {
    let dir = TempDir::new("shared");
    let mut writer = MetricsDb::open(&dir.file()).unwrap();
    let reader = writer.clone(); // as the console has, while the machine runs

    let metrics = MetricsCollection::default();
    metrics.inc(&Counter::new("hits", ""));
    writer.write(&metrics.take_batch()).unwrap();

    assert_eq!(reader.totals().unwrap()[0].total, 1);
  }

  #[test]
  fn counts_are_kept_by_the_hour() {
    let dir = TempDir::new("hours");
    let mut store = MetricsDb::open(&dir.file()).unwrap();
    let hits = Counter::new("hits", "");
    let metrics = MetricsCollection::default();
    let ten_am = UNIX_EPOCH + Duration::from_secs(1_000 * 3600 + 10 * 3600);

    let mut flush_at = |at: SystemTime, count: u64| {
      metrics.add(&hits, count);
      let mut batch = metrics.take_batch();
      batch.taken_at = at;
      store.write(&batch).unwrap();
    };
    flush_at(ten_am + Duration::from_secs(60), 2);
    flush_at(ten_am + Duration::from_secs(59 * 60), 3);
    flush_at(ten_am + Duration::from_secs(3 * 3600), 1);

    let hours: Vec<_> = store
      .counts_by_hour("hits", ten_am)
      .unwrap()
      .into_iter()
      .map(|h| (h.hour, h.count))
      .collect();
    let hour = millis(ten_am);
    assert_eq!(hours, vec![(hour, 5), (hour + 3 * HOUR_MS, 1)]);

    // asked from partway through an hour, that hour is included
    let later = store
      .counts_by_hour("hits", ten_am + Duration::from_secs(1800))
      .unwrap();
    assert_eq!(later.len(), 2);
    assert!(
      store
        .counts_by_hour("other", UNIX_EPOCH)
        .unwrap()
        .is_empty()
    );
  }

  #[tokio::test]
  async fn a_reset_counts_from_zero_and_keeps_the_lifetime_total() {
    let dir = TempDir::new("reset");
    let store = MetricsDb::open(&dir.file()).unwrap();
    let flipper = Counter::new("left_flipper", "").category("Drivers");
    let sling = Counter::new("left_sling", "").category("Drivers");
    let drains = Counter::new("drains", "").category("Ball Management");
    let metrics = MetricsCollection::default();
    metrics.begin_store_task(store.clone());

    metrics.add(&flipper, 10);
    metrics.add(&sling, 4);
    metrics.add(&drains, 7);
    metrics.reset_counter("left_flipper"); // the counts before it are flushed with it
    metrics.add(&flipper, 3);
    written(&metrics, &store).await;

    let since_reset = |store: &MetricsDb| -> Vec<(String, u64, u64, bool)> {
      store
        .totals()
        .unwrap()
        .into_iter()
        .map(|t| (t.metric, t.total, t.since_reset, t.reset_at.is_some()))
        .collect()
    };
    assert_eq!(
      since_reset(&store),
      vec![
        ("drains".into(), 7, 7, false),
        ("left_flipper".into(), 13, 3, true),
        ("left_sling".into(), 4, 4, false),
      ]
    );

    metrics.add(&sling, 1);
    metrics.reset_category("Drivers");
    written(&metrics, &store).await;
    assert_eq!(
      since_reset(&store),
      vec![
        ("drains".into(), 7, 7, false),
        ("left_flipper".into(), 13, 0, true),
        ("left_sling".into(), 5, 0, true),
      ]
    );
  }

  #[tokio::test]
  async fn a_metric_not_counted_in_recent_games_is_found() {
    let dir = TempDir::new("unhit");
    let store = MetricsDb::open(&dir.file()).unwrap();
    let sling = Counter::new("sling", "");
    let spinner = Counter::new("spinner", "");
    let tilt = Counter::new("tilt", "");
    let metrics = MetricsCollection::default();
    metrics.begin_store_task(store.clone());

    metrics.inc(&tilt); // outside a game, so it doesn't count
    for game in 0..4 {
      metrics.begin_game();
      metrics.inc(&sling);
      if game == 1 {
        metrics.inc(&spinner);
      }
      metrics.end_game();
    }
    written(&metrics, &store).await;

    let found: Vec<_> = store
      .games_since_counted(&["sling", "spinner", "tilt", "never_closed"], 10)
      .unwrap()
      .into_iter()
      .map(|m| (m.metric, m.games))
      .collect();
    assert_eq!(
      found,
      vec![
        ("sling".into(), Some(0)),
        ("spinner".into(), Some(2)),
        ("tilt".into(), None),
        ("never_closed".into(), None),
      ]
    );

    // looking back over fewer games than it's been
    let spinner = store.games_since_counted(&["spinner"], 2).unwrap();
    assert_eq!(spinner[0].games, None);
  }

  #[tokio::test]
  async fn bars_hold_counts_and_the_games_counted_in() {
    let dir = TempDir::new("bars");
    let store = MetricsDb::open(&dir.file()).unwrap();
    let sling = Counter::new("sling", "");
    let spinner = Counter::new("spinner", "");
    let metrics = MetricsCollection::default();
    metrics.begin_store_task(store.clone());

    metrics.inc(&sling); // outside a game
    for game in 0..4 {
      metrics.begin_game();
      metrics.add(&sling, 2);
      if game == 1 {
        metrics.add(&spinner, 5);
      }
      metrics.end_game();
    }
    written(&metrics, &store).await;

    let bars = store
      .bars(
        &["sling", "spinner", "never_counted"],
        BarRange::ThreeDays,
        false,
      )
      .unwrap();
    assert_eq!(bars.edges.len(), 25);
    // everything was just now, in the last bar
    assert_eq!(bars.games[23], 4);
    assert_eq!(bars.games.iter().sum::<u32>(), 4);
    let last = |counter: &CounterBars| {
      (
        counter.counts[23],
        counter.counts_in_games[23],
        counter.games_counted_in[23],
      )
    };
    assert_eq!(last(&bars.counters[0]), (9, 8, 4));
    assert_eq!(last(&bars.counters[1]), (5, 5, 1));
    assert_eq!(last(&bars.counters[2]), (0, 0, 0));

    // all of it, in one bar of an hour
    let all = store.bars(&["sling"], BarRange::All, false).unwrap();
    assert_eq!(all.width, crate::BarWidth::Hour);
    assert_eq!(all.counters[0].counts, [9]);

    // the 3 days before end where these start, and hold nothing
    let previous = store
      .previous_bars(&["sling"], BarRange::ThreeDays, false)
      .unwrap();
    assert_eq!(previous.edges[24], bars.edges[0]);
    assert_eq!(previous.counters[0].counts.iter().sum::<u64>(), 0);
    metrics.close().await;
  }

  #[test]
  fn it_keeps_when_it_was_last_written() {
    let dir = TempDir::new("written");
    let mut store = MetricsDb::open(&dir.file()).unwrap();
    assert_eq!(store.last_written().unwrap(), None);

    let metrics = MetricsCollection::default();
    metrics.inc(&Counter::new("hits", ""));
    let batch = metrics.take_batch();
    store.write(&batch).unwrap();
    assert_eq!(store.last_written().unwrap(), Some(millis(batch.taken_at)));
  }

  #[tokio::test]
  async fn the_collection_reads_what_has_been_flushed() {
    let dir = TempDir::new("read");
    let store = MetricsDb::open(&dir.file()).unwrap();
    let hits = Counter::new("hits", "");
    let metrics = MetricsCollection::default();
    metrics.begin_store_task(store.clone());
    metrics.read_from(store.clone());

    metrics.add(&hits, 3);
    written(&metrics, &store).await;
    metrics.add(&hits, 1); // not flushed yet

    assert_eq!(metrics.totals().unwrap()[0].total, 3);
    metrics.close().await;
  }

  /// Waits for everything recorded to be written, then carries on writing to the same store
  async fn written(metrics: &MetricsCollection, store: &MetricsDb) {
    metrics.close().await;
    metrics.begin_store_task(store.clone());
  }

  #[test]
  fn samples_are_read_back_from_a_time_on() {
    let dir = TempDir::new("samples");
    let mut store = MetricsDb::open(&dir.file()).unwrap();
    let score = Sample::<u32>::new("score", "");
    let metrics = MetricsCollection::default();

    metrics.record(&score, 1);
    metrics.record(&score, 2); // likely the same millisecond
    store.write(&metrics.take_batch()).unwrap();
    let values: Vec<_> = store
      .samples("score", UNIX_EPOCH)
      .unwrap()
      .iter()
      .map(|s| s.value)
      .collect();
    assert_eq!(values, vec![1.0, 2.0]);

    let future = SystemTime::now() + Duration::from_secs(3600);
    assert!(store.samples("score", future).unwrap().is_empty());
  }

  #[test]
  fn a_folder_from_the_old_store_isnt_opened() {
    let dir = TempDir::new("old");
    std::fs::create_dir_all(dir.0.join("metrics.db")).unwrap();
    let err = MetricsDb::open(&dir.0.join("metrics.db")).err().unwrap();
    assert!(err.to_string().contains("frontbox-metrics-import"));
  }

  /// A fresh directory for a test's database, removed afterwards
  struct TempDir(PathBuf);

  impl TempDir {
    fn new(name: &str) -> Self {
      let dir =
        std::env::temp_dir().join(format!("frontbox-metrics-{name}-{}", std::process::id()));
      let _ = std::fs::remove_dir_all(&dir);
      Self(dir)
    }

    fn file(&self) -> PathBuf {
      self.0.join("metrics.redb")
    }
  }

  impl Drop for TempDir {
    fn drop(&mut self) {
      let _ = std::fs::remove_dir_all(&self.0);
    }
  }
}
