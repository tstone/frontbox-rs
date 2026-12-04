//! Copies metrics from the folder older versions of Frontbox kept them in (a stoolap database, `metrics.db`) into a
//! `metrics.redb` file. Run it once per machine, with the app stopped:
//!
//! ```text
//! frontbox-metrics-import /path/to/metrics.db /path/to/metrics.redb
//! ```
//!
//! The old folder is left as it was. Counts keep the hour they were flushed in, which is all the new file keeps of
//! when they happened.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use frontbox_metrics::{
  CountDelta, Counter, GameId, GameRecord, MetricKind, MetricsBatch, MetricsDb, MetricsStore,
  SampleRecord, StoreResult,
};
use stoolap::{Database, Value};

const HOUR_MS: u64 = 60 * 60 * 1000;

fn main() -> ExitCode {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let [from, to] = args.as_slice() else {
    eprintln!("usage: frontbox-metrics-import <old metrics.db folder> <new metrics.redb file>");
    return ExitCode::FAILURE;
  };
  match import(Path::new(from), Path::new(to)) {
    Ok(imported) => {
      println!(
        "Imported {} metrics, {} games, {} samples, and {} counts into {to}",
        imported.definitions, imported.games, imported.samples, imported.counts
      );
      ExitCode::SUCCESS
    }
    Err(e) => {
      eprintln!("Couldn't import {from}: {e}");
      ExitCode::FAILURE
    }
  }
}

/// How many rows of each table were copied
struct Imported {
  definitions: usize,
  games: usize,
  samples: usize,
  counts: usize,
}

fn import(from: &Path, to: &Path) -> StoreResult<Imported> {
  if !from.is_dir() {
    return Err(format!("{} isn't a folder of old metrics", from.display()).into());
  }
  let old = Database::open(&format!("file://{}", from.display()))?;
  let mut new = MetricsDb::open(to)?;
  if !new.totals()?.is_empty() || !new.games(UNIX_EPOCH)?.is_empty() {
    return Err(format!("{} already has metrics. Import into a new file", to.display()).into());
  }
  let mut names = Names::default();

  // definitions, games and samples carry their own times, so they go in together
  let mut first = batch_at(SystemTime::now());
  for row in old.query(
    "SELECT metric, kind, sample_type, label, description, category FROM metrics",
    (),
  )? {
    let row = row?;
    let mut definition = Counter::new("", "").definition().clone();
    definition.key = names.get(row.get(0)?);
    definition.label = names.get(row.get(3)?);
    definition.desc = names.get(row.get(4)?);
    definition.category = row.get::<Option<String>>(5)?.map(|c| names.get(c));
    if row.get::<String>(1)? == "sample" {
      definition.kind = MetricKind::Sample {
        type_name: names.get(row.get::<Option<String>>(2)?.unwrap_or_default()),
      };
    }
    first.definitions.push(definition);
  }

  for row in old.query(
    "SELECT id, started_at, ended_at, player_count FROM games",
    (),
  )? {
    let row = row?;
    first.games.push(GameRecord {
      id: GameId(row.get::<i64>(0)? as u64),
      started_at: time(&row.get(1)?)?,
      ended_at: time(&row.get(2)?)?,
      player_count: row.get::<i64>(3)? as u8,
    });
  }

  for row in old.query(
    "SELECT metric, value, game_id, player, recorded_at FROM samples",
    (),
  )? {
    let row = row?;
    first.samples.push(SampleRecord {
      metric: names.get(row.get(0)?),
      value: row.get(1)?,
      game: row.get::<Option<i64>>(2)?.map(|id| GameId(id as u64)),
      player: row.get::<Option<i64>>(3)?.map(|player| player as u8),
      recorded_at: time(&row.get(4)?)?,
    });
  }

  let imported_without_counts = (
    first.definitions.len(),
    first.games.len(),
    first.samples.len(),
  );
  new.write(&first)?;

  // the start of each hour → (metric, game) → how much it counted
  let mut hours: BTreeMap<u64, BTreeMap<(&'static str, Option<u64>), u64>> = BTreeMap::new();
  let mut counts = 0;
  for row in old.query(
    "SELECT metric, count, game_id, flushed_at FROM counts",
    (),
  )? {
    let row = row?;
    let flushed_at = millis(time(&row.get(3)?)?);
    let key = (
      names.get(row.get(0)?),
      row.get::<Option<i64>>(2)?.map(|id| id as u64),
    );
    *hours
      .entry(flushed_at - flushed_at % HOUR_MS)
      .or_default()
      .entry(key)
      .or_default() += row.get::<i64>(1)? as u64;
    counts += 1;
  }
  for (hour, deltas) in hours {
    let mut batch = batch_at(UNIX_EPOCH + Duration::from_millis(hour));
    batch.counts = deltas
      .into_iter()
      .map(|((metric, game), count)| CountDelta {
        metric,
        game: game.map(GameId),
        count,
      })
      .collect();
    new.write(&batch)?;
  }

  // every counter's total should come out the same
  let new_totals: HashMap<String, u64> = new
    .totals()?
    .into_iter()
    .map(|total| (total.metric, total.total))
    .collect();
  for row in old.query("SELECT metric, SUM(count) FROM counts GROUP BY metric", ())? {
    let row = row?;
    let metric: String = row.get(0)?;
    let old_total = row.get::<i64>(1)? as u64;
    let new_total = new_totals.get(&metric).copied().unwrap_or(0);
    if old_total != new_total {
      return Err(format!("'{metric}' totals {old_total} in the old metrics but {new_total} in the new file").into());
    }
  }

  let (definitions, games, samples) = imported_without_counts;
  Ok(Imported {
    definitions,
    games,
    samples,
    counts,
  })
}

fn batch_at(taken_at: SystemTime) -> MetricsBatch {
  MetricsBatch {
    taken_at,
    definitions: Vec::new(),
    counts: Vec::new(),
    samples: Vec::new(),
    games: Vec::new(),
    resets: Vec::new(),
  }
}

fn time(value: &Value) -> StoreResult<SystemTime> {
  let time = value
    .as_timestamp()
    .ok_or_else(|| format!("expected a time, found {value:?}"))?;
  Ok(UNIX_EPOCH + Duration::from_millis(time.timestamp_millis().max(0) as u64))
}

fn millis(time: SystemTime) -> u64 {
  time
    .duration_since(UNIX_EPOCH)
    .map(|since| since.as_millis() as u64)
    .unwrap_or(0)
}

/// The batches take `&'static str`. This tool runs once and exits, so each distinct string is leaked once.
#[derive(Default)]
struct Names(HashMap<String, &'static str>);

impl Names {
  fn get(&mut self, name: String) -> &'static str {
    if let Some(name) = self.0.get(&name) {
      return name;
    }
    let leaked: &'static str = Box::leak(name.clone().into_boxed_str());
    self.0.insert(name, leaked);
    leaked
  }
}
