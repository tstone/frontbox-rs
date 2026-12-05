use std::cell::Cell;
use std::time::Instant;

use fast_protocol::SwitchState;
use tokio::sync::mpsc;

use crate::app::app_sender::Attribution;
use crate::metrics::MetricsDb;
use crate::prelude::*;

pub trait AppTracer {
  /// Called once at boot. `config` is what the app was booted with. `metrics` is the database flushed metrics are written to, for reading their history; `None`
  /// when the app has no `metrics_path`, or it couldn't be opened.
  fn init(
    &mut self,
    hardware: &Hardware,
    config: &AppConfig,
    tx: mpsc::UnboundedSender<TracerControlEvent>,
    metrics: Option<MetricsDb>,
  );
  fn sender(&self) -> mpsc::UnboundedSender<TracerMessage>;
}

/// What a tracer is sent
#[derive(Debug, Clone)]
pub enum TracerMessage {
  Trace(Trace),
  /// Sent once for each unit of work the run loop handles, after it's handled, including every tick
  WorkHandled(HandledWork),
}

/// A [`TraceEvent`], and where it came from
#[derive(Debug, Clone, serde::Serialize)]
pub struct Trace {
  /// The id of the work it happened during (see [`HandledWork`]), or `None` outside of any, as at boot
  pub work: Option<u64>,
  /// The system that sent the trace itself, through its context: a status report, a driver or LED change, or anything
  /// else sent with `ctx.trace`. `None` for traces the run loop sends, such as activity changes, spawns and events; the
  /// system the work was for is the `by` of its [`HandledWork`].
  pub system: Option<u64>,
  /// When it was sent, in microseconds since the run loop started
  pub loop_us: u64,
  pub event: TraceEvent,
}

/// An event with no work, system or time, as for a tracer's own tests
impl From<TraceEvent> for Trace {
  fn from(event: TraceEvent) -> Self {
    Self {
      work: None,
      system: None,
      loop_us: 0,
      event,
    }
  }
}

/// One unit of work the run loop handled: a message from its queue, a tick, a timer firing, or a tracer's command. What
/// it caused names its `id`: messages queued while it was handled have it as their `cause`, and traces sent then have
/// it as their `work`. A message passing a trace on (`AppMessage::TracerEvent`) isn't work of its own, so has no record.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HandledWork {
  /// Unique among all work
  pub id: u64,
  /// The work being handled when this was queued. `None` for a root: from the machine, a tracer, a tick, or a timer.
  pub cause: Option<u64>,
  /// The system that queued it, or whose timer fired
  pub by: Option<u64>,
  /// For a timer firing, the work that created the timer (its `CreateTimer`)
  pub scheduled_by: Option<u64>,
  /// What it was: a message's name (`EmitEvent`, `SetState`), `Tick`, `Timer`, or a tracer command's name
  pub label: &'static str,
  /// The type name of the event, state or routine it carried, if any
  pub type_name: Option<&'static str>,
  /// When handling started, in microseconds since the run loop started
  pub loop_us: u64,
  pub duration_us: u64,
  /// Messages waiting in the queue as it was handled. 0 for a timer firing, which happens during a tick.
  pub queue_depth: usize,
  /// Systems that an event it delivered skipped as inactive, in groups that were active. Their children were skipped
  /// too. Empty when no tracer is attached.
  pub skipped: Vec<u64>,
}

impl HandledWork {
  /// The record of work `id`, with nothing else known yet
  pub(crate) fn new(id: u64, label: &'static str) -> Self {
    Self {
      id,
      cause: None,
      by: None,
      scheduled_by: None,
      label,
      type_name: None,
      loop_us: 0,
      duration_us: 0,
      queue_depth: 0,
      skipped: Vec::new(),
    }
  }
}

#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TraceEvent {
  Event {
    type_name: &'static str,
    event: Option<serde_json::Value>,
    sender: Option<u64>,
  },
  SystemSpawned {
    id: u64,
    name: &'static str,
    /// The system that spawned it, or `None` at the top level
    parent: Option<u64>,
    /// Whether it started active, which it doesn't under an inactive parent
    active: bool,
    /// Whether it's a `Group`, in which case `name` is the group's own name
    group: bool,
    /// Whether it was spawned public, so it's found wherever its parent is
    public: bool,
    /// What it's for, from [`System::description`](crate::systems::System::description)
    description: Option<&'static str>,
  },
  /// What was found for each system a system needs (see [`System::requires`](crate::systems::System::requires)),
  /// once systems have spawned, and again whenever it changes
  SystemDependenciesChecked {
    id: u64,
    dependencies: Vec<CheckedDependency>,
  },
  SystemDespawned {
    id: u64,
    cause: DespawnCause,
  },
  SystemActiveStateChange {
    id: u64,
    active: bool,
    cause: ActivityCause,
  },
  /// A state changed value. `None` once its owner despawned, so no system sets it.
  StateChange {
    name: &'static str,
    value: Option<serde_json::Value>,
  },
  /// A slot changed hands, or the systems waiting to get it back changed. See [slots](crate::systems::slot).
  SlotChange {
    /// The slot type's name
    name: &'static str,
    holder: Option<SlotHolder>,
    /// The systems that get it back, most recent last
    previous: Vec<SlotHolder>,
  },
  DriverStateChange {
    driver_id: usize,
    state: DriverState,
  },
  DriverModeChange {
    driver_id: usize,
    mode: DriverMode,
  },
  SwitchStateChange {
    switch_id: usize,
    state: SwitchState,
  },
  LedsRGBChange {
    expansion: u8,
    breakout: Option<u8>,
    states: Vec<(u8, Rgb)>,
  },
  ConfigsInUse {
    configs: Vec<ConfigView>,
  },
  ConfigChange {
    config: ConfigView,
  },
  RoutineStarted {
    routine: &'static str,
    origin: u64,
  },
  /// A routine was started while one of the same type was already running, so the start was ignored
  RoutineRejected {
    routine: &'static str,
    origin: u64,
    running_origin: u64,
  },
  /// The routine was handed to a participant
  RoutineStep {
    routine: &'static str,
    participant: u64,
  },
  RoutineSkipped {
    routine: &'static str,
    participant: &'static str,
    reason: RoutineSkipReason,
  },
  /// The routine's origin is inactive, so it won't move on until the origin is active again
  RoutinePaused {
    routine: &'static str,
  },
  RoutineResumed {
    routine: &'static str,
  },
  /// The participant's step is over
  RoutineStepEnded {
    routine: &'static str,
    participant: u64,
    ending: StepEnding,
  },
  /// The current participant halted the routine. It completes once its origin is active.
  RoutineHalted {
    routine: &'static str,
    participant: u64,
  },
  RoutineCompleted {
    routine: &'static str,
    origin: u64,
    completion: RoutineCompletion,
  },
  /// The routine's origin was despawned before it completed
  RoutineAbandoned {
    routine: &'static str,
    origin: u64,
  },
  /// A system reported its status, for tracers only, with
  /// [`SystemContext::report_status`](crate::systems::SystemContext::report_status)
  SystemStatusReported {
    id: u64,
    status: serde_json::Value,
  },
  /// A system started a timer (`ctx.timers`). `timer` is the id `ctx.timers` returned for it.
  TimerCreated {
    system: u64,
    timer: u64,
    /// The type name of each event it sends, in the order it sends them
    signals: Vec<&'static str>,
    /// Milliseconds before each firing. 0 for `Timer::Now`.
    interval_ms: u64,
    /// How many times it fires, or `None` for one that fires until it's cancelled
    fires: Option<u16>,
  },
  TimerCancelled {
    system: u64,
    timer: u64,
  },
  /// Time stops counting toward the timer until it's resumed
  TimerPaused {
    system: u64,
    timer: u64,
  },
  TimerResumed {
    system: u64,
    timer: u64,
  },
  /// The timer sent its system `signal`, by type name. The system's handling is the work this trace names.
  TimerFired {
    system: u64,
    timer: u64,
    signal: &'static str,
  },
  /// The timer fired for the last time
  TimerCompleted {
    system: u64,
    timer: u64,
  },
  /// The timer's system was despawned before the timer completed
  TimerAbandoned {
    system: u64,
    timer: u64,
  },
}

/// Why a routine participant didn't get a step
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum RoutineSkipReason {
  /// No system of its type is running
  Missing,
  Inactive,
}

/// Why a system became active, or stopped being active
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum ActivityCause {
  /// Its parent activated or deactivated it
  Parent { id: u64 },
  /// An ancestor became active or stopped, and the change reached it. `id` is the ancestor where it started.
  Ancestor { id: u64 },
  /// Its own `is_active` changed. `during` is what was being delivered when the framework noticed: an event's type name,
  /// or `"tick"`. Usually a state change just before it is what changed it.
  IsActive { during: Option<&'static str> },
}

/// Why a system was despawned
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum DespawnCause {
  /// It despawned itself
  Itself,
  /// One of its handlers panicked
  Panicked,
  /// It replaced itself with another system
  Replaced,
  /// Its parent despawned it
  Parent { id: u64 },
  /// An ancestor was despawned. `id` is the ancestor where it started.
  Ancestor { id: u64 },
}

/// How a routine participant's step came to an end
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum StepEnding {
  /// It completed its step
  Completed,
  /// It halted the routine
  Halted,
  /// It was despawned or deactivated mid-step
  Stopped,
  /// The routine's origin cancelled it
  Cancelled,
  /// The routine's origin was despawned
  Abandoned,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum DriverState {
  Fired,
  On,
  Off,
}

/// An operator config and its current value, for tracers to show and edit
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigView {
  pub key: &'static str,
  pub label: &'static str,
  pub desc: &'static str,
  pub type_name: &'static str,
  pub domain: ConfigDomain,
  pub default: ConfigDomainValue,
  pub value: ConfigDomainValue,
  /// The value as the operator menu shows it
  pub display: String,
}

impl ConfigView {
  pub fn new(definition: &ConfigDefinition, value: ConfigDomainValue) -> Self {
    Self {
      key: definition.key,
      label: definition.label,
      desc: definition.desc,
      type_name: definition.type_name,
      domain: definition.domain.clone(),
      default: definition.default,
      value,
      display: definition.format(value),
    }
  }
}

/// The tracers attached to the run loop. Only the run loop holds it, on its one thread.
pub(crate) struct TracerSenders {
  txs: Vec<mpsc::UnboundedSender<TracerMessage>>,
  /// When the run loop started, which trace times count from
  started: Instant,
  /// The id of the work being handled, which a trace sent without its own attribution is given
  work: Cell<Option<u64>>,
}

impl TracerSenders {
  pub fn new(txs: Vec<mpsc::UnboundedSender<TracerMessage>>) -> Self {
    Self {
      txs,
      started: Instant::now(),
      work: Cell::default(),
    }
  }

  pub fn is_attached(&self) -> bool {
    !self.txs.is_empty()
  }

  /// Send the event, attributed to the work being handled and to no system, as the run loop sends it
  pub fn send(&self, event: TraceEvent) {
    let work = self.work.get();
    self.send_attributed(
      event,
      Attribution {
        cause: work,
        by: None,
      },
    );
  }

  /// Send the event, attributed to `attribution`: the work it was sent during, and the system that sent it
  pub fn send_attributed(&self, event: TraceEvent, attribution: Attribution) {
    if !self.is_attached() {
      return;
    }
    let trace = Trace {
      work: attribution.cause,
      system: attribution.by,
      loop_us: self.loop_us(Instant::now()),
      event,
    };
    self.send_to_all(TracerMessage::Trace(trace));
  }

  /// Send the event `build` returns, calling it only when a tracer is attached. For events that are costly to build.
  pub fn send_lazy(&self, build: impl FnOnce() -> TraceEvent) {
    if self.is_attached() {
      self.send(build());
    }
  }

  /// Attribute traces sent from now on to the work `work`, returning the work they were attributed to before
  pub fn set_work(&self, work: Option<u64>) -> Option<u64> {
    self.work.replace(work)
  }

  /// Send the record of work that started at `started`, filling in its times
  pub fn work_handled(&self, started: Instant, mut work: HandledWork) {
    if !self.is_attached() {
      return;
    }
    work.loop_us = self.loop_us(started);
    work.duration_us = started.elapsed().as_micros() as u64;
    self.send_to_all(TracerMessage::WorkHandled(work));
  }

  /// Microseconds from the run loop starting to `at`
  fn loop_us(&self, at: Instant) -> u64 {
    at.saturating_duration_since(self.started).as_micros() as u64
  }

  fn send_to_all(&self, message: TracerMessage) {
    if let [tracer] = self.txs.as_slice() {
      tracer.send(message).ok();
      return;
    }
    for tracer in &self.txs {
      tracer.send(message.clone()).ok();
    }
  }
}

/// Events (commands, really) which are sent from Tracer clients to the main application
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TracerControlEvent {
  CloseSwitch {
    switch_id: usize,
  },
  OpenSwitch {
    switch_id: usize,
  },
  /// Set an operator config that's in use, as the menu would. Unknown keys and values outside the domain are ignored.
  SetConfig {
    key: String,
    value: ConfigDomainValue,
  },
  /// Play a sound from the content folder, as a scene previewed in the console reaches one of its sounds. Sent on to
  /// systems as [`SoundPreviewRequested`].
  PlaySound(SoundPreviewRequested),
  /// Play a music track from a time, over the game's music, as the console's track editor does to hear its loop. Sent
  /// on to systems as [`MusicAuditionRequested`].
  AuditionMusic(MusicAuditionRequested),
  /// Stop the track from `AuditionMusic`, going back to the game's music. Sent on to systems as [`MusicAuditionEnded`].
  EndAudition,
  /// Read every power filter board now, rather than at its next reading. Sent on to systems as
  /// [`PowerFilterReadRequested`].
  ReadPowerFilters,
}

impl TracerControlEvent {
  /// The variant's name, for [`HandledWork::label`]
  pub(crate) fn label(&self) -> &'static str {
    match self {
      TracerControlEvent::CloseSwitch { .. } => "CloseSwitch",
      TracerControlEvent::OpenSwitch { .. } => "OpenSwitch",
      TracerControlEvent::SetConfig { .. } => "SetConfig",
      TracerControlEvent::PlaySound(_) => "PlaySound",
      TracerControlEvent::AuditionMusic(_) => "AuditionMusic",
      TracerControlEvent::EndAudition => "EndAudition",
      TracerControlEvent::ReadPowerFilters => "ReadPowerFilters",
    }
  }
}

/// A tracer asked for every power filter board to be read now. `PowerFilterSystem` reads them, and starts reading any
/// that had stopped answering again.
#[derive(Debug, Clone, serde::Serialize, Event)]
pub struct PowerFilterReadRequested;

/// A tracer asked for a music track from the content folder to be played from `from` seconds in, over whatever music
/// the game has asked for, until [`MusicAuditionEnded`]. `MusicSystem` plays it.
#[derive(Debug, Clone, serde::Serialize, Event)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MusicAuditionRequested {
  /// Its name as music, such as `music/district.mp3`
  pub track: String,
  pub from: f64,
}

/// A tracer is done with the track from [`MusicAuditionRequested`], and the game's music plays again
#[derive(Debug, Clone, serde::Serialize, Event)]
pub struct MusicAuditionEnded;

/// A tracer asked for a sound from the content folder to be played, at `volume` (1.0 is as recorded), from `skip` seconds
/// in, and cut off after `length` seconds if given. `SoundSystem` plays it.
#[derive(Debug, Clone, serde::Serialize, Event)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SoundPreviewRequested {
  pub sound: String,
  pub volume: f32,
  pub skip: f32,
  pub length: Option<f32>,
  /// Its volume at times after it starts, each in seconds, moving in a line from one to the next and holding the last,
  /// as a scene's sound follows its layer's volume. Empty keeps `volume`.
  pub volumes: Vec<(f32, f32)>,
}
