//! The shape of the app's tick loop: which systems do what on ticks, and when that changes. A tick runs every system's
//! `on_tick` and `on_render`, so it happens many times a second and is shown as a summary rather than tick by tick.

use std::collections::VecDeque;

use frontbox_core::prelude::app_tracer::{HandledWork, TraceEvent};

use crate::macros::short_name;
use crate::protocol::{Snapshot, TickBucket, TickLoopEntry, TickLoopView, TickMember, TickStats};

/// `HandledWork::label` for a tick
pub(crate) const TICK_LABEL: &str = "Tick";
/// How far back tick rates and durations are measured
const STATS_WINDOW_US: u64 = 5_000_000;
/// A member leaves once it hasn't been seen for this many of its longest recent gaps between sightings...
const LEAVE_GAPS: u64 = 4;
/// ...but never sooner than this, so one done every few ticks doesn't come and go
const LEAVE_MIN_US: u64 = 3_000_000;
/// ...nor later than this
const LEAVE_MAX_US: u64 = 60_000_000;
/// Sightings kept beyond the stats window, to measure a member's gaps between them
const GAPS_MEASURED: usize = 8;
/// Members that left remembered, so one that comes back doesn't keep coming and going
const DEPARTED_KEPT: usize = 64;
/// Changes this close after the last one are folded into it, as when a mode starts several things over a few ticks
const MERGE_US: u64 = 1_000_000;
/// Entries kept in the history of changes
const HISTORY_KEPT: usize = 40;
/// Recent ticks, by id, that late traces and the work they caused are matched against
const RECENT_TICKS_KEPT: usize = 256;
/// Work whose traces arrived before its record, by id
const WAITING_KEPT: usize = 512;
/// How much of the run loop's time each `TickBucket` sums up
pub(crate) const TICK_BUCKET_US: u64 = 100_000;
/// Buckets kept: five minutes of them
const BUCKETS_KEPT: usize = 3000;

/// Follows every tick's record, the traces sent during it, and the work it caused, and keeps the members of the loop:
/// each a system and something it does on ticks. A member joins when first seen and leaves once it hasn't been seen
/// for a while, measured by how often it's done.
pub(crate) struct TickLoop {
  members: Vec<Member>,
  next_member: u32,
  /// Oldest first, without the stretch in progress
  history: VecDeque<TickLoopEntry>,
  stretch: Stretch,
  /// Ticks in the stats window, oldest first
  samples: VecDeque<TickSample>,
  /// Ids of recent ticks, in order
  recent_ticks: VecDeque<u64>,
  /// What traces said of work whose record hasn't arrived, by work id, oldest first
  waiting: VecDeque<(u64, WaitingWork)>,
  /// Displays drawn since the last tick's record, which drew them
  displays_drawn: Vec<String>,
  /// The latest tick: its id, and when it started (`HandledWork::loop_us`)
  latest: Option<(u64, u64)>,
  /// Members that left, latest last, with the longest gap they'd been seen to leave and when they were last seen, so
  /// one that comes back waits at least as long as the gap it was away before leaving again
  departed: VecDeque<(MemberKey, u64)>,
  /// Members that joined and left since the shape was last taken (`take_change`)
  joined: Vec<TickMember>,
  left: Vec<TickMember>,
  ticks_since_stats: usize,
  /// Closed buckets of ticks, oldest first
  series: VecDeque<TickBucket>,
  /// The bucket ticks are being added to
  bucket: Option<BucketTotals>,
  /// Buckets closed since the last `take_stats`
  new_buckets: Vec<TickBucket>,
}

impl TickLoop {
  pub fn new() -> Self {
    Self {
      members: Vec::new(),
      next_member: 0,
      history: VecDeque::new(),
      stretch: Stretch::default(),
      samples: VecDeque::new(),
      recent_ticks: VecDeque::new(),
      departed: VecDeque::new(),
      waiting: VecDeque::new(),
      displays_drawn: Vec::new(),
      latest: None,
      joined: Vec::new(),
      left: Vec::new(),
      ticks_since_stats: 0,
      series: VecDeque::new(),
      bucket: None,
      new_buckets: Vec::new(),
    }
  }

  /// A trace sent during the work `work`, or queued during it by a system
  pub fn trace(&mut self, work: u64, system: Option<u64>, event: &TraceEvent, snapshot: &Snapshot) {
    let Some(effect) = trace_effect(event, snapshot) else {
      return;
    };
    if self.is_recent_tick(work) {
      self.observe(system, effect, false, work);
      return;
    }
    let waiting = match self.waiting.iter_mut().find(|(id, _)| *id == work) {
      Some((_, waiting)) => waiting,
      None => {
        if self.waiting.len() >= WAITING_KEPT {
          self.waiting.pop_front();
        }
        self.waiting.push_back((work, WaitingWork::default()));
        &mut self.waiting.back_mut().unwrap().1
      }
    };
    waiting.changed_state |= matches!(event, TraceEvent::StateChange { .. });
    waiting.effects.push((system, effect));
  }

  /// A display was drawn, by the tick being handled
  pub fn display_drawn(&mut self, display: &str) {
    if !self.displays_drawn.iter().any(|name| name == display) {
      self.displays_drawn.push(display.to_string());
    }
  }

  /// The record of work the run loop handled. Says whether it's a tick, work a tick caused, and if so whether it
  /// changed anything.
  pub fn work_handled(&mut self, work: &HandledWork, now_ms: u64) -> WorkOrigin {
    let waiting = self
      .waiting
      .iter()
      .position(|(id, _)| *id == work.id)
      .and_then(|index| self.waiting.remove(index))
      .map(|(_, waiting)| waiting)
      .unwrap_or_default();

    if work.label == TICK_LABEL {
      self.tick(work, waiting, now_ms);
      return WorkOrigin::Tick;
    }
    let Some(tick) = work.cause.filter(|cause| self.is_recent_tick(*cause)) else {
      return WorkOrigin::Other;
    };
    let name = work.type_name.map(short_name).unwrap_or_default();
    if work.label == "SetState" && !waiting.changed_state {
      self.observe(work.by, format!("re-set {name}, unchanged"), true, tick);
      return WorkOrigin::TickNoChange;
    }
    self.observe(work.by, work_effect(work.label, &name), false, tick);
    WorkOrigin::TickChange
  }

  /// The members that joined and left since this was last called, if any did, with the loop as it is now
  pub fn take_change(&mut self, now_ms: u64) -> Option<TickLoopView> {
    if self.joined.is_empty() && self.left.is_empty() {
      return None;
    }
    let joined = std::mem::take(&mut self.joined);
    let left = std::mem::take(&mut self.left);
    let now_us = self.now_us();

    // a change soon after the last one is folded into it, so a mode starting several things over a few ticks is one,
    // and the stretch since it carries on
    let folds = self
      .stretch
      .from_us
      .is_some_and(|from| now_us.saturating_sub(from) < MERGE_US);
    if folds
      && let Some(TickLoopEntry::Changed {
        joined: was_joined,
        left: was_left,
        ..
      }) = self.history.back_mut()
    {
      fold(was_joined, was_left, joined, left);
    } else {
      let stretch = std::mem::replace(&mut self.stretch, Stretch::starting(now_us, now_ms));
      if stretch.ticks > 0 {
        self.push_history(stretch.entry(Some((now_ms, now_us))));
      }
      self.push_history(TickLoopEntry::Changed {
        at_ms: now_ms,
        at_us: now_us,
        joined,
        left,
      });
    }
    Some(self.view())
  }

  /// Rates and durations, if any ticks have been handled since this was last called
  pub fn take_stats(&mut self) -> Option<TickStats> {
    if self.ticks_since_stats == 0 {
      return None;
    }
    self.ticks_since_stats = 0;
    Some(TickStats {
      buckets: std::mem::take(&mut self.new_buckets),
      ..self.stats()
    })
  }

  /// The loop as it is now: its members, rates, and the history of changes, newest first
  pub fn view(&self) -> TickLoopView {
    let stats = self.stats();
    TickLoopView {
      members: stats.members.clone(),
      history: self.history.iter().rev().cloned().collect(),
      stats,
      series: self.series.iter().cloned().collect(),
    }
  }

  /// Forgets the history of changes, keeping the members and starting a new stretch
  pub fn clear_history(&mut self, now_ms: u64) {
    self.history.clear();
    self.series.clear();
    self.new_buckets.clear();
    self.stretch = Stretch::starting(self.now_us(), now_ms);
  }

  fn tick(&mut self, work: &HandledWork, waiting: WaitingWork, now_ms: u64) {
    if self.recent_ticks.len() >= RECENT_TICKS_KEPT {
      self.recent_ticks.pop_front();
    }
    self.recent_ticks.push_back(work.id);
    self.latest = Some((work.id, work.loop_us));
    if self.stretch.from_us.is_none() {
      self.stretch = Stretch::starting(work.loop_us, now_ms);
    }
    self.stretch.add(work.duration_us);
    self.ticks_since_stats += 1;
    self.add_to_bucket(work);
    self.samples.push_back(TickSample {
      loop_us: work.loop_us,
      duration_us: work.duration_us,
      queue_depth: work.queue_depth,
    });
    while self
      .samples
      .front()
      .is_some_and(|sample| sample.loop_us + STATS_WINDOW_US < work.loop_us)
    {
      self.samples.pop_front();
    }

    for (system, effect) in waiting.effects {
      self.observe(system, effect, false, work.id);
    }
    for display in std::mem::take(&mut self.displays_drawn) {
      self.observe(None, format!("drew display {display}"), false, work.id);
    }
    self.leave_unseen(work.loop_us);
  }

  /// Notes that the tick `tick` did `effect`, the member for it joining if it's new
  /// Notes that the tick `tick` did `effect`, the member for it joining if it's new. `no_effect` is for what changes
  /// nothing (a state set to the value it had), whose members come and go without a change to the loop's shape.
  fn observe(&mut self, system: Option<u64>, effect: String, no_effect: bool, tick: u64) {
    let at_us = self.tick_start(tick);
    if let Some(member) = self
      .members
      .iter_mut()
      .find(|member| member.key.system == system && member.key.effect == effect)
    {
      member.seen(tick, at_us);
      return;
    }
    let key = MemberKey {
      system,
      effect,
      no_effect,
    };
    let mut member = Member::new(self.next_member, key.clone(), tick, at_us);
    // back after leaving: it's done this seldom, so it waits at least that long before leaving again
    if let Some(index) = self
      .departed
      .iter()
      .position(|(departed, _)| *departed == key)
    {
      let (_, last_seen) = self.departed.remove(index).unwrap();
      member.longest_gap_us = at_us.saturating_sub(last_seen);
    }
    self.next_member += 1;
    if !no_effect {
      self.joined.push(member.view(at_us));
    }
    self.members.push(member);
  }

  fn leave_unseen(&mut self, now_us: u64) {
    let mut index = 0;
    while index < self.members.len() {
      if self.members[index].gone(now_us) {
        let member = self.members.remove(index);
        if self.departed.len() >= DEPARTED_KEPT {
          self.departed.pop_front();
        }
        self
          .departed
          .push_back((member.key.clone(), *member.sightings.back().unwrap()));
        if !member.key.no_effect {
          self.left.push(member.view(now_us));
        }
      } else {
        index += 1;
      }
    }
  }

  fn stats(&self) -> TickStats {
    let ticks = self.samples.len();
    let span_us = match (self.samples.front(), self.samples.back()) {
      (Some(first), Some(last)) if last.loop_us > first.loop_us => last.loop_us - first.loop_us,
      _ => 0,
    };
    let per_second = |count: usize| {
      if span_us == 0 {
        0.0
      } else {
        count.saturating_sub(1) as f32 * 1_000_000.0 / span_us as f32
      }
    };
    let now_us = self.now_us();
    TickStats {
      ticks_per_second: per_second(ticks),
      duration_avg_us: (self.samples.iter().map(|s| s.duration_us).sum::<u64>()
        / ticks.max(1) as u64) as u32,
      duration_max_us: self
        .samples
        .iter()
        .map(|s| s.duration_us)
        .max()
        .unwrap_or(0) as u32,
      queue_depth_avg: self.samples.iter().map(|s| s.queue_depth).sum::<usize>() as f32
        / ticks.max(1) as f32,
      members: self
        .members
        .iter()
        .map(|member| member.view(now_us))
        .collect(),
      stretch: (self.stretch.ticks > 0).then(|| self.stretch.entry(None)),
      buckets: Vec::new(),
    }
  }

  fn is_recent_tick(&self, work: u64) -> bool {
    self.recent_ticks.binary_search(&work).is_ok()
  }

  /// When the tick `tick` started, or the latest tick if it's not known
  fn tick_start(&self, tick: u64) -> u64 {
    match self.latest {
      Some((id, at_us)) if id == tick => at_us,
      _ => self.now_us(),
    }
  }

  fn now_us(&self) -> u64 {
    self.latest.map_or(0, |(_, at_us)| at_us)
  }

  /// Adds a tick to the bucket for its span of time, closing the one before when it's in a later span
  fn add_to_bucket(&mut self, work: &HandledWork) {
    let from_us = work.loop_us - work.loop_us % TICK_BUCKET_US;
    if self
      .bucket
      .as_ref()
      .is_some_and(|bucket| bucket.from_us != from_us)
      && let Some(closed) = self.bucket.take()
    {
      let closed = closed.bucket();
      if self.series.len() >= BUCKETS_KEPT {
        self.series.pop_front();
      }
      self.series.push_back(closed.clone());
      self.new_buckets.push(closed);
    }
    let bucket = self.bucket.get_or_insert(BucketTotals {
      from_us,
      ..BucketTotals::default()
    });
    bucket.ticks += 1;
    bucket.duration_total_us += work.duration_us;
    bucket.duration_max_us = bucket.duration_max_us.max(work.duration_us);
    bucket.queue_depth_max = bucket.queue_depth_max.max(work.queue_depth);
  }

  fn push_history(&mut self, entry: TickLoopEntry) {
    if self.history.len() >= HISTORY_KEPT {
      self.history.pop_front();
    }
    self.history.push_back(entry);
  }
}

/// Where a piece of work came from, as far as the tick loop goes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkOrigin {
  Tick,
  /// Caused by a tick, and changed something: a state set to a new value, an event, a spawn, a timer
  TickChange,
  /// Caused by a tick, and changed nothing: a state set to the value it had
  TickNoChange,
  Other,
}

/// Who does what on ticks. A field such as whether it's done in `on_tick` or `on_render` would go here.
#[derive(Clone, PartialEq, Eq)]
struct MemberKey {
  system: Option<u64>,
  /// What's done, ignoring values, ids, and times: "set LEDs", "emitted BallSearchStarted"
  effect: String,
  /// Whether doing it changes nothing, as setting a state to the value it had
  no_effect: bool,
}

struct Member {
  id: u32,
  key: MemberKey,
  /// When it joined, as `HandledWork::loop_us`
  since_us: u64,
  last_tick: u64,
  /// When it was seen, oldest first: those in the stats window, and at least the last few
  sightings: VecDeque<u64>,
  /// The longest it's gone without being seen since it joined, or the gap it came back after if it had left
  longest_gap_us: u64,
}

impl Member {
  fn new(id: u32, key: MemberKey, tick: u64, at_us: u64) -> Self {
    Self {
      id,
      key,
      since_us: at_us,
      last_tick: tick,
      sightings: VecDeque::from([at_us]),
      longest_gap_us: 0,
    }
  }

  /// Seen on `tick`, which started at `at_us`. Seen more than once on a tick counts once.
  fn seen(&mut self, tick: u64, at_us: u64) {
    if tick == self.last_tick {
      return;
    }
    self.last_tick = tick;
    if let Some(last) = self.sightings.back() {
      self.longest_gap_us = self.longest_gap_us.max(at_us.saturating_sub(*last));
    }
    self.sightings.push_back(at_us);
    while self.sightings.len() > GAPS_MEASURED + 1
      && self
        .sightings
        .front()
        .is_some_and(|first| first + STATS_WINDOW_US < at_us)
    {
      self.sightings.pop_front();
    }
  }

  /// Whether it hasn't been seen for long enough that it's no longer done
  fn gone(&self, now_us: u64) -> bool {
    let last = *self.sightings.back().unwrap();
    let recent: Vec<u64> = self
      .sightings
      .iter()
      .rev()
      .take(GAPS_MEASURED + 1)
      .copied()
      .collect();
    let longest_gap = recent
      .windows(2)
      .map(|pair| pair[0] - pair[1])
      .max()
      .unwrap_or(0);
    let wait =
      (longest_gap.max(self.longest_gap_us) * LEAVE_GAPS).clamp(LEAVE_MIN_US, LEAVE_MAX_US);
    now_us.saturating_sub(last) > wait
  }

  /// How often it's been done over the stats window
  fn per_second(&self, now_us: u64) -> f32 {
    let from = now_us.saturating_sub(STATS_WINDOW_US).max(self.since_us);
    let span_us = now_us.saturating_sub(from);
    let seen = self.sightings.iter().filter(|at| **at >= from).count();
    if span_us == 0 {
      0.0
    } else {
      seen as f32 * 1_000_000.0 / span_us as f32
    }
  }

  /// As clients are sent it, with how often it's been done up to `now_us`
  fn view(&self, now_us: u64) -> TickMember {
    TickMember {
      id: self.id,
      system: self.key.system,
      effect: self.key.effect.clone(),
      no_effect: self.key.no_effect,
      per_second: self.per_second(now_us),
    }
  }
}

/// A run of ticks with no change in members
#[derive(Default)]
struct Stretch {
  /// When it started: its first tick's `loop_us`, and the console's clock
  from_us: Option<u64>,
  from_ms: u64,
  ticks: u64,
  duration_total_us: u64,
  duration_max_us: u64,
}

impl Stretch {
  fn starting(from_us: u64, from_ms: u64) -> Self {
    Self {
      from_us: Some(from_us),
      from_ms,
      ..Self::default()
    }
  }

  fn add(&mut self, duration_us: u64) {
    self.ticks += 1;
    self.duration_total_us += duration_us;
    self.duration_max_us = self.duration_max_us.max(duration_us);
  }

  /// As an entry, ending at `to` (the console's time, and the run loop's), or still going
  fn entry(&self, to: Option<(u64, u64)>) -> TickLoopEntry {
    TickLoopEntry::Steady {
      from_ms: self.from_ms,
      to_ms: to.map(|(ms, _)| ms),
      from_us: self.from_us.unwrap_or(0),
      to_us: to.map(|(_, us)| us),
      ticks: self.ticks,
      duration_avg_us: (self.duration_total_us / self.ticks.max(1)) as u32,
      duration_max_us: self.duration_max_us as u32,
    }
  }
}

/// The ticks added to a bucket so far
#[derive(Default)]
struct BucketTotals {
  from_us: u64,
  ticks: u32,
  duration_total_us: u64,
  duration_max_us: u64,
  queue_depth_max: usize,
}

impl BucketTotals {
  fn bucket(&self) -> TickBucket {
    TickBucket {
      from_us: self.from_us,
      ticks: self.ticks,
      duration_avg_us: (self.duration_total_us / u64::from(self.ticks.max(1))) as u32,
      duration_max_us: self.duration_max_us as u32,
      queue_depth_max: self.queue_depth_max as u32,
    }
  }
}

struct TickSample {
  loop_us: u64,
  duration_us: u64,
  queue_depth: usize,
}

/// What traces said of work before its record arrived
#[derive(Default)]
struct WaitingWork {
  effects: Vec<(Option<u64>, String)>,
  /// Whether a state changed value, which a `SetState` that set it to the value it had doesn't do
  changed_state: bool,
}

/// Adds a change to the one before it. A member that joined in the one before and has now left was only passing.
fn fold(
  was_joined: &mut Vec<TickMember>,
  was_left: &mut Vec<TickMember>,
  joined: Vec<TickMember>,
  left: Vec<TickMember>,
) {
  for member in left {
    match was_joined.iter().position(|other| other.id == member.id) {
      Some(index) => {
        was_joined.remove(index);
      }
      None => was_left.push(member),
    }
  }
  was_joined.extend(joined);
}

/// What a trace says was done, ignoring values, ids, and times. `None` for what isn't something done.
fn trace_effect(event: &TraceEvent, snapshot: &Snapshot) -> Option<String> {
  let system_name = |id: u64| {
    snapshot
      .systems
      .iter()
      .find(|system| system.id == id)
      .map_or_else(|| format!("system {id}"), |system| short_name(system.name))
  };
  let driver_name = |id: usize| {
    snapshot
      .hardware
      .as_ref()
      .and_then(|hardware| hardware.drivers.by_id(&id))
      .map_or_else(|| format!("driver {id}"), |driver| driver.name.to_string())
  };
  Some(match event {
    TraceEvent::Event { type_name, .. } => format!("emitted {}", short_name(type_name)),
    TraceEvent::LedsRGBChange { .. } => "set LEDs".into(),
    TraceEvent::DriverStateChange { driver_id, .. } => format!("drove {}", driver_name(*driver_id)),
    TraceEvent::DriverModeChange { driver_id, .. } => {
      format!("changed the mode of {}", driver_name(*driver_id))
    }
    TraceEvent::SwitchStateChange { .. } => "changed a switch".into(),
    TraceEvent::SystemStatusReported { .. } => "reported its status".into(),
    TraceEvent::SystemActiveStateChange { id, .. } => {
      format!("changed whether {} is active", system_name(*id))
    }
    TraceEvent::StateChange { name, .. } => format!("set {}", short_name(name)),
    TraceEvent::SlotChange { name, .. } => format!("changed who holds {}", short_name(name)),
    TraceEvent::SystemSpawned { name, .. } => format!("spawned {}", short_name(name)),
    TraceEvent::SystemDespawned { id, .. } => format!("despawned {}", system_name(*id)),
    TraceEvent::SystemDependenciesChecked { .. } => "checked dependencies".into(),
    TraceEvent::RoutineStarted { routine, .. }
    | TraceEvent::RoutineRejected { routine, .. }
    | TraceEvent::RoutineStep { routine, .. }
    | TraceEvent::RoutinePaused { routine }
    | TraceEvent::RoutineResumed { routine }
    | TraceEvent::RoutineStepEnded { routine, .. }
    | TraceEvent::RoutineHalted { routine, .. }
    | TraceEvent::RoutineCompleted { routine, .. }
    | TraceEvent::RoutineAbandoned { routine, .. } => {
      format!("moved {} along", short_name(routine))
    }
    TraceEvent::RoutineSkipped { routine, .. } => format!("moved {} along", short_name(routine)),
    TraceEvent::TimerCreated { .. } => "started a timer".into(),
    TraceEvent::TimerCancelled { .. } => "cancelled a timer".into(),
    TraceEvent::TimerPaused { .. } | TraceEvent::TimerResumed { .. } => {
      "paused or resumed a timer".into()
    }
    TraceEvent::TimerFired { .. }
    | TraceEvent::TimerCompleted { .. }
    | TraceEvent::TimerAbandoned { .. } => {
      return None;
    }
    TraceEvent::ConfigsInUse { .. } | TraceEvent::ConfigChange { .. } => return None,
  })
}

/// What work caused by a tick does, from its label and the short name of what it carried
fn work_effect(label: &str, name: &str) -> String {
  match label {
    "EmitEvent" | "EmitEventOriginFirst" | "EmitEventToOthers" => format!("emitted {name}"),
    "SetState" => format!("set {name}"),
    "CreateTimer" => format!("started timer {name}"),
    "CancelTimer" => format!("cancelled timer {name}"),
    "SetTimerPaused" => format!("paused or resumed timer {name}"),
    "StartRoutine" => format!("started {name}"),
    _ if name.is_empty() => label.to_string(),
    _ => format!("{label} {name}"),
  }
}
