use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use tokio::sync::mpsc;

use crate::app::app_sender::{AppSender, QueuedMessage};

use super::*;

/// What these tests call the top level, which this harness keeps as a group of its own
const ROOT_GROUP_NAME: &str = "root";
use crate::app::app_message::AppMessage;
use crate::app::app_tracer::TracerSenders;
use crate::app::run_loop::{
  apply_to_system, apply_to_systems, emit_event_to_origin, emit_event_to_others,
};
use crate::app::{Groups, GroupsExt};
use crate::prelude::*;

/// What the test systems did, in order, so tests can check the sequence across systems
type Log = Rc<RefCell<Vec<String>>>;

#[derive(Serialize, Event, Clone)]
struct Sequencing;

/// A participant that completes its step right away, or waits to be told
struct Step<const N: usize> {
  log: Log,
  complete_now: bool,
  /// The name of the group it was spawned into
  group: &'static str,
}

impl<const N: usize> System for Step<N> {
  fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
    if routine.is::<Sequencing>() {
      self
        .log
        .borrow_mut()
        .push(format!("step {N} in {}", self.group));
      if self.complete_now {
        ctx.routines.complete_step::<Sequencing>();
      }
    }
  }
}

/// A participant that waits, and whose activity the test controls
struct Toggled {
  active: Rc<Cell<bool>>,
}

impl System for Toggled {
  fn on_routine(&mut self, _routine: &dyn Event, _ctx: &SystemContext) {}

  fn is_active(&self, _ctx: &SystemContext) -> bool {
    self.active.get()
  }
}

struct Origin {
  log: Log,
}

impl System for Origin {
  fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
    log_completion(&self.log, event);
  }
}

/// Logs "completed", or "halted" for a halted routine
fn log_completion(log: &Log, event: &dyn Event) {
  if let Some(done) = event.downcast_ref::<RoutineCompleted<Sequencing>>() {
    let entry = match done.completion {
      RoutineCompletion::AllSteps => "completed",
      RoutineCompletion::Halted => "halted",
      RoutineCompletion::Cancelled => "cancelled",
    };
    log.borrow_mut().push(entry.to_string());
  }
}

/// An origin whose activity the test controls
struct OriginToggled {
  log: Log,
  active: Rc<Cell<bool>>,
}

impl System for OriginToggled {
  fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
    log_completion(&self.log, event);
  }

  fn is_active(&self, _ctx: &SystemContext) -> bool {
    self.active.get()
  }
}

#[derive(Serialize, Event)]
struct CleanedUp;

/// A system that isn't a participant, watching the routine's events. Optionally emits `CleanedUp` when it starts.
struct Watcher {
  log: Log,
  clean_up: bool,
}

impl System for Watcher {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<RoutineStarted<Sequencing>>() {
      self.log.borrow_mut().push("saw started".to_string());
      if self.clean_up {
        ctx.emit(CleanedUp);
      }
    } else if event.is::<CleanedUp>() {
      self.log.borrow_mut().push("cleaned up".to_string());
    } else if event.is::<RoutineCompleted<Sequencing>>() {
      self.log.borrow_mut().push("saw completed".to_string());
    }
  }
}

/// A system that leaves `on_routine` alone
struct Bystander;

impl System for Bystander {}

struct Harness {
  base: AppState,
  groups: Groups,
  routines: Routines,
  tx: AppSender,
  rx: mpsc::UnboundedReceiver<QueuedMessage>,
  tracers: TracerSenders,
  log: Log,
  /// Groups by name, so tests can refer to them that way
  group_ids: HashMap<&'static str, GroupId>,
}

impl Harness {
  fn new(definition: RoutineDefinition) -> Self {
    let (tx, rx) = AppSender::channel();
    let mut groups = Groups::new();
    groups.insert(ROOT_GROUP, SystemGroup::new());

    Self {
      base: AppState::default(),
      groups,
      routines: Routines::new(HashMap::from([(TypeId::of::<Sequencing>(), definition)])),
      tx,
      rx,
      tracers: TracerSenders::new(Vec::new()),
      log: Rc::default(),
      group_ids: HashMap::from([(ROOT_GROUP_NAME, ROOT_GROUP)]),
    }
  }

  /// The group with this name, spawned if there isn't one yet
  fn group(&mut self, name: &'static str) -> GroupId {
    if let Some(id) = self.group_ids.get(name) {
      return *id;
    }
    let id = GroupId::next();
    self.groups.insert(id, SystemGroup::new());
    self.group_ids.insert(name, id);
    id
  }

  fn spawn(&mut self, group: &'static str, system: impl System + 'static) -> SystemHandle {
    let id = self.group(group);
    let container = SystemContainer::new(system);
    let handle = SystemHandle::new(container.id(), id);
    self.groups[&id].insert(container);
    handle
  }

  fn step<const N: usize>(&mut self, group: &'static str, complete_now: bool) -> SystemHandle {
    let log = self.log.clone();
    self.spawn(
      group,
      Step::<N> {
        log,
        complete_now,
        group,
      },
    )
  }

  fn origin(&mut self, group: &'static str) -> SystemHandle {
    let log = self.log.clone();
    self.spawn(group, Origin { log })
  }

  fn watcher(&mut self, clean_up: bool) -> SystemHandle {
    let log = self.log.clone();
    self.spawn(ROOT_GROUP_NAME, Watcher { log, clean_up })
  }

  fn ctx(&self, handle: SystemHandle) -> SystemContext<'_> {
    SystemContext::new(&self.base, handle, &self.groups, self.tx.during(None))
  }

  /// Process routine messages and events the way the run loop does, until there are none left
  fn pump(&mut self) {
    while let Ok(queued) = self.rx.try_recv() {
      match queued.message {
        AppMessage::StartRoutine(start) => {
          let type_id = start.type_id;
          if let Some(started) = self.routines.start(start, &self.groups, &self.tracers) {
            self.broadcast(started.event.as_ref());
            let _ = self.tx.send(AppMessage::BeginRoutine(type_id));
          }
        }
        AppMessage::BeginRoutine(type_id) => self.routines.begin(
          type_id,
          &self.groups,
          &self.base,
          self.tx.during(None),
          &self.tracers,
        ),
        AppMessage::EmitEvent(_, event) => self.broadcast(event.event.as_ref()),
        AppMessage::EmitEventOriginFirst(origin, event) => {
          emit_event_to_origin(
            origin,
            event,
            &self.groups,
            &self.base,
            self.tx.during(None),
            &self.tracers,
          );
        }
        AppMessage::EmitEventToOthers(origin, event) => {
          emit_event_to_others(
            origin,
            event,
            &self.groups,
            &self.base,
            self.tx.during(None),
            &self.tracers,
          );
        }
        AppMessage::CompleteRoutineStep(caller, type_id) => self.routines.complete_step(
          caller,
          type_id,
          &self.groups,
          &self.base,
          self.tx.during(None),
          &self.tracers,
        ),
        AppMessage::CancelRoutine(caller, routine_id) => self.routines.cancel(
          caller,
          routine_id,
          &self.groups,
          self.tx.during(None),
          &self.tracers,
        ),
        AppMessage::HaltRoutine(caller, type_id) => self.routines.halt(
          caller,
          type_id,
          &self.groups,
          &self.base,
          self.tx.during(None),
          &self.tracers,
        ),
        AppMessage::SystemActivityChanged(handle) => self.routines.system_activation_changed(
          &[handle],
          &self.groups,
          &self.base,
          self.tx.during(None),
          &self.tracers,
        ),
        _ => {}
      }
    }
  }

  fn broadcast(&self, event: &dyn Event) {
    apply_to_systems(
      &self.groups,
      &self.base,
      self.tx.during(None),
      &self.tracers,
      |system, ctx| {
        system.on_event(event, ctx);
      },
    );
  }

  /// The run loop tells routines about a change it made itself, after making it
  fn changed(&mut self, handles: &[SystemHandle]) {
    self.routines.system_activation_changed(
      handles,
      &self.groups,
      &self.base,
      self.tx.during(None),
      &self.tracers,
    );
    self.pump();
  }

  /// The framework checks a system's `is_active` whenever it touches it, e.g. on each tick
  fn touch(&mut self, handle: SystemHandle) {
    apply_to_system(
      handle,
      &self.groups,
      &self.base,
      self.tx.during(None),
      &self.tracers,
      |_, _| (),
    );
    self.pump();
  }

  fn despawn(&mut self, handle: SystemHandle) {
    self
      .groups
      .get_mut(&handle.group)
      .unwrap()
      .remove(handle.id);
    self.changed(&[handle]);
  }

  /// Returns the routine's id
  fn start(&mut self, origin: SystemHandle) -> u64 {
    let routine_id = self.ctx(origin).routines.start(Sequencing);
    self.pump();
    routine_id
  }

  /// Returns the routine's id
  fn start_with_interval(&mut self, origin: SystemHandle, interval: Duration) -> u64 {
    let routine_id = self
      .ctx(origin)
      .routines
      .new(Sequencing)
      .interval(interval)
      .start();
    self.pump();
    routine_id
  }

  fn cancel(&mut self, caller: SystemHandle, routine_id: u64) {
    self.ctx(caller).routines.cancel(routine_id);
    self.pump();
  }

  /// Time passes, as the run loop's tick tells routines
  fn tick(&mut self, delta: Duration) {
    self.routines.tick(
      delta,
      &self.groups,
      &self.base,
      self.tx.during(None),
      &self.tracers,
    );
    self.pump();
  }

  fn complete(&mut self, participant: SystemHandle) {
    self.ctx(participant).routines.complete_step::<Sequencing>();
    self.pump();
  }

  fn halt(&mut self, participant: SystemHandle) {
    self.ctx(participant).routines.halt::<Sequencing>();
    self.pump();
  }

  fn set_group_active(&mut self, name: &'static str, active: bool) {
    let key = self.group(name);
    self.groups[&key].set_active(active);
    let handles = self.groups.handles_in(key);
    self.changed(&handles);
  }

  fn is_running(&self) -> bool {
    self.routines.is_running(TypeId::of::<Sequencing>())
  }

  fn log(&self) -> Vec<String> {
    self.log.borrow().clone()
  }
}

#[test]
fn runs_participants_in_order_then_signals_the_origin() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.step::<2>(ROOT_GROUP_NAME, true);
  h.step::<1>(ROOT_GROUP_NAME, true);

  h.start(origin);

  assert_eq!(h.log(), ["step 1 in root", "step 2 in root", "completed"]);
  assert!(!h.is_running());
}

#[test]
fn waits_for_a_later_completion() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start(origin);
  assert_eq!(h.log(), ["step 1 in root"]);

  h.complete(first);
  assert_eq!(h.log(), ["step 1 in root", "step 2 in root", "completed"]);
}

#[test]
fn empty_and_undefined_routines_complete_immediately() {
  let mut h = Harness::new(routine![]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.start(origin);
  assert_eq!(h.log(), ["completed"]);

  let mut h = Harness::new(routine![]);
  h.routines = Routines::default();
  let origin = h.origin(ROOT_GROUP_NAME);
  h.start(origin);
  assert_eq!(h.log(), ["completed"]);
}

#[test]
fn a_second_start_is_ignored_while_running() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let step = h.step::<1>(ROOT_GROUP_NAME, false);

  h.start(origin);
  h.start(origin);
  assert_eq!(h.log(), ["step 1 in root"]);

  h.complete(step);
  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn every_instance_of_a_type_takes_a_step_before_the_next_type() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  h.step::<1>(ROOT_GROUP_NAME, true);
  h.step::<1>("player", true);
  h.step::<2>(ROOT_GROUP_NAME, true);
  let origin = h.origin("player");

  h.start(origin);

  assert_eq!(
    h.log(),
    [
      "step 1 in root",
      "step 1 in player",
      "step 2 in root",
      "completed"
    ]
  );
}

#[test]
fn participants_are_found_wherever_they_are() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  h.step::<1>("player", true);
  h.step::<2>(ROOT_GROUP_NAME, true);
  let origin = h.origin(ROOT_GROUP_NAME);

  h.start(origin);

  assert_eq!(h.log(), ["step 1 in player", "step 2 in root", "completed"]);
}

#[test]
fn only_active_groups_take_a_step() {
  let mut h = Harness::new(routine![Step<1>]);
  h.step::<1>("player 1", true);
  h.step::<1>("player 2", true);
  h.step::<1>("player 3", true);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.set_group_active("player 2", false);

  h.start(origin);

  assert_eq!(
    h.log(),
    ["step 1 in player 1", "step 1 in player 3", "completed"]
  );
}

#[test]
fn an_interval_waits_between_instances_of_a_type() {
  let mut h = Harness::new(routine![Step<1>]);
  h.step::<1>("player 1", true);
  h.step::<1>("player 2", true);
  let origin = h.origin(ROOT_GROUP_NAME);

  h.ctx(origin)
    .routines
    .new(Sequencing)
    .interval(Duration::from_millis(100))
    .start();
  h.pump();
  assert_eq!(h.log(), ["step 1 in player 1"]);

  h.tick(Duration::from_millis(100));
  assert_eq!(
    h.log(),
    ["step 1 in player 1", "step 1 in player 2", "completed"]
  );
}

#[test]
fn inactive_participants_are_skipped() {
  let mut h = Harness::new(routine![Toggled, Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.spawn(
    ROOT_GROUP_NAME,
    Toggled {
      active: Rc::new(Cell::new(false)),
    },
  );
  h.step::<1>(ROOT_GROUP_NAME, true);

  h.start(origin);

  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn only_the_current_participant_can_complete() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  let second = h.step::<2>(ROOT_GROUP_NAME, false);

  h.start(origin);
  h.complete(second);
  h.complete(origin);
  assert_eq!(h.log(), ["step 1 in root"]);

  // a duplicate completion from the first step doesn't skip the second
  h.ctx(first).routines.complete_step::<Sequencing>();
  h.ctx(first).routines.complete_step::<Sequencing>();
  h.pump();
  assert_eq!(h.log(), ["step 1 in root", "step 2 in root"]);
}

#[test]
fn a_participant_despawned_mid_step_counts_as_complete() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start(origin);
  h.despawn(first);

  assert_eq!(h.log(), ["step 1 in root", "step 2 in root", "completed"]);
}

#[test]
fn a_participant_deactivated_mid_step_counts_as_complete() {
  let mut h = Harness::new(routine![Toggled, Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let active = Rc::new(Cell::new(true));
  h.spawn(
    ROOT_GROUP_NAME,
    Toggled {
      active: active.clone(),
    },
  );
  let toggled = h.groups[&ROOT_GROUP].get_id::<Toggled>().unwrap();
  h.step::<1>(ROOT_GROUP_NAME, true);

  h.start(origin);
  assert!(h.log().is_empty());

  // nothing happens until the framework next checks the system
  active.set(false);
  assert!(h.log().is_empty());
  h.touch(SystemHandle::new(toggled, ROOT_GROUP));

  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn a_group_deactivated_and_reactivated_in_a_row_still_ends_the_step() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin("player");
  h.step::<1>("player", false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start(origin);
  // a poll in between would never see the group inactive
  h.set_group_active("player", false);
  h.set_group_active("player", true);

  assert_eq!(h.log(), ["step 1 in player", "step 2 in root", "completed"]);
}

#[test]
fn copies_of_a_template_each_take_their_own_step() {
  #[derive(Clone)]
  struct Waiting;

  impl System for Waiting {
    fn on_routine(&mut self, _routine: &dyn Event, _ctx: &SystemContext) {}
  }

  let mut h = Harness::new(routine![Waiting, Step<1>]);
  // as when a template is spawned into each player's group
  let template = ChildSystemContainer::new(Waiting);
  let player1 = h.group("player 1");
  let player2 = h.group("player 2");
  for group in [player1, player2] {
    let container = template.clone().to_system_container();
    h.groups[&group].insert(container);
  }
  let first = SystemHandle::new(*h.groups[&player1].ids()[0], player1);
  let second = SystemHandle::new(*h.groups[&player2].ids()[0], player2);
  assert_ne!(first.id, second.id, "each copy gets its own id");
  h.step::<1>(ROOT_GROUP_NAME, true);
  let origin = h.origin(ROOT_GROUP_NAME);

  h.start(origin);
  // the second copy's step hasn't begun, so its completion doesn't count
  h.complete(second);
  h.complete(first);
  assert!(h.log().is_empty());

  h.complete(second);
  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn pauses_while_the_origin_is_inactive() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin("player");
  h.step::<1>("player", false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start(origin);
  // the step in progress counts as complete once its participant is inactive, but the routine goes no further
  h.set_group_active("player", false);
  assert_eq!(h.log(), ["step 1 in player"]);
  assert!(h.is_running());

  h.set_group_active("player", true);
  assert_eq!(h.log(), ["step 1 in player", "step 2 in root", "completed"]);
}

#[test]
fn the_signal_waits_for_the_origin() {
  let mut h = Harness::new(routine![Step<1>]);
  let active = Rc::new(Cell::new(true));
  let origin = h.spawn(
    ROOT_GROUP_NAME,
    OriginToggled {
      log: h.log.clone(),
      active: active.clone(),
    },
  );
  let step = h.step::<1>(ROOT_GROUP_NAME, false);

  h.start(origin);
  active.set(false);
  h.complete(step);
  assert_eq!(h.log(), ["step 1 in root"]);
  assert!(h.is_running());

  active.set(true);
  h.touch(origin);
  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn abandoned_when_the_origin_is_despawned() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start(origin);
  h.despawn(origin);
  h.complete(first);

  assert_eq!(h.log(), ["step 1 in root"]);
  assert!(!h.is_running());
}

#[test]
fn the_origin_gets_the_routine_back() {
  #[derive(Serialize, Event, Clone)]
  struct Draining {
    balls: u8,
  }

  struct Counter {
    log: Log,
  }

  impl System for Counter {
    fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
      if let Some(done) = event.downcast_ref::<RoutineCompleted<Draining>>() {
        self
          .log
          .borrow_mut()
          .push(format!("{} balls", done.routine.balls));
      }
    }
  }

  let mut h = Harness::new(routine![]);
  let log = h.log.clone();
  let origin = h.spawn(ROOT_GROUP_NAME, Counter { log });

  h.ctx(origin).routines.start(Draining { balls: 3 });
  h.pump();

  assert_eq!(h.log(), ["3 balls"]);
}

#[test]
fn test_context_records_starts_and_completions() {
  let mut test_ctx = TestContext::default();

  let mut step = Step::<1> {
    log: Rc::default(),
    complete_now: true,
    group: ROOT_GROUP_NAME,
  };
  step.on_routine(&Sequencing, &test_ctx.sys_ctx());
  assert!(test_ctx.routine_step_completed::<Sequencing>());

  test_ctx.sys_ctx().routines.start(Sequencing);
  let started = test_ctx.routines_started();
  assert_eq!(started.len(), 1);
  assert!(started[0].as_ref().is::<Sequencing>());
}

#[test]
fn participants_without_on_routine_complete() {
  let mut h = Harness::new(routine![Bystander, Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.spawn(ROOT_GROUP_NAME, Bystander);
  h.step::<1>(ROOT_GROUP_NAME, true);

  h.start(origin);

  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn started_and_completed_are_broadcast_around_the_steps() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.watcher(false);
  let step = h.step::<1>(ROOT_GROUP_NAME, false);

  h.start(origin);
  assert_eq!(h.log(), ["saw started", "step 1 in root"]);

  h.complete(step);
  assert_eq!(
    h.log(),
    [
      "saw started",
      "step 1 in root",
      "completed",
      "saw completed"
    ]
  );
}

/// An origin that carries on from the routine: it emits `CleanedUp`, and turns `ending` on
struct OriginCarriesOn {
  log: Log,
  ending: Rc<Cell<bool>>,
}

impl System for OriginCarriesOn {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<RoutineCompleted<Sequencing>>() {
      self.log.borrow_mut().push("completed".to_string());
      self.ending.set(true);
      ctx.emit(CleanedUp);
    }
  }
}

/// A watcher that's only active once the origin carries on from the routine
struct WatcherAfterwards {
  log: Log,
  ending: Rc<Cell<bool>>,
}

impl System for WatcherAfterwards {
  fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
    if event.is::<RoutineCompleted<Sequencing>>() {
      self.log.borrow_mut().push("saw completed".to_string());
    }
  }

  fn is_active(&self, _ctx: &SystemContext) -> bool {
    self.ending.get()
  }
}

#[test]
fn the_origin_carries_on_before_everyone_else_hears_completed() {
  let mut h = Harness::new(routine![Step<1>]);
  let ending = Rc::new(Cell::new(false));
  // spawned before the origin, so a single broadcast would reach it before the origin turns it on
  let log = h.log.clone();
  h.spawn(
    ROOT_GROUP_NAME,
    WatcherAfterwards {
      log,
      ending: ending.clone(),
    },
  );
  h.watcher(false);
  let log = h.log.clone();
  let origin = h.spawn(ROOT_GROUP_NAME, OriginCarriesOn { log, ending });
  h.step::<1>(ROOT_GROUP_NAME, true);

  h.start(origin);

  assert_eq!(
    h.log(),
    [
      "saw started",
      "step 1 in root",
      "completed",
      "cleaned up",
      "saw completed",
      "saw completed"
    ]
  );
}

#[test]
fn what_listeners_emit_on_started_lands_before_the_first_step() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.watcher(true);
  h.step::<1>(ROOT_GROUP_NAME, true);

  h.start(origin);

  assert_eq!(
    h.log(),
    [
      "saw started",
      "cleaned up",
      "step 1 in root",
      "completed",
      "saw completed"
    ]
  );
}

#[test]
fn empty_and_undefined_routines_still_broadcast_both_events() {
  let mut h = Harness::new(routine![]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.watcher(false);
  h.start(origin);
  assert_eq!(h.log(), ["saw started", "completed", "saw completed"]);

  let mut h = Harness::new(routine![]);
  h.routines = Routines::default();
  let origin = h.origin(ROOT_GROUP_NAME);
  h.watcher(false);
  h.start(origin);
  assert_eq!(h.log(), ["saw started", "completed", "saw completed"]);
}

#[test]
fn a_rejected_start_broadcasts_nothing() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.step::<1>(ROOT_GROUP_NAME, false);
  h.watcher(false);

  h.start(origin);
  h.start(origin);

  assert_eq!(h.log(), ["saw started", "step 1 in root"]);
}

#[test]
fn an_abandoned_routine_never_completes() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let step = h.step::<1>(ROOT_GROUP_NAME, false);
  h.watcher(false);

  h.start(origin);
  h.despawn(origin);
  h.complete(step);

  assert_eq!(h.log(), ["saw started", "step 1 in root"]);
}

#[test]
fn a_halt_skips_the_remaining_participants() {
  let mut h = Harness::new(routine![Step<1>, Step<2>, Step<3>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.step::<1>(ROOT_GROUP_NAME, true);
  let second = h.step::<2>(ROOT_GROUP_NAME, false);
  h.step::<3>(ROOT_GROUP_NAME, true);

  h.start(origin);
  h.halt(second);

  assert_eq!(h.log(), ["step 1 in root", "step 2 in root", "halted"]);
  assert!(!h.is_running());
}

#[test]
fn only_the_current_participant_can_halt() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  let second = h.step::<2>(ROOT_GROUP_NAME, false);

  h.start(origin);
  h.halt(second);
  h.halt(origin);
  assert_eq!(h.log(), ["step 1 in root"]);

  h.complete(first);
  assert_eq!(h.log(), ["step 1 in root", "step 2 in root"]);
}

#[test]
fn a_halt_waits_for_the_origin() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let active = Rc::new(Cell::new(true));
  let origin = h.spawn(
    ROOT_GROUP_NAME,
    OriginToggled {
      log: h.log.clone(),
      active: active.clone(),
    },
  );
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start(origin);
  active.set(false);
  h.halt(first);
  assert_eq!(h.log(), ["step 1 in root"]);
  assert!(h.is_running());

  // still halted once the origin is back: the next participant isn't handed the routine
  active.set(true);
  h.touch(origin);
  assert_eq!(h.log(), ["step 1 in root", "halted"]);
}

#[test]
fn test_context_records_halts() {
  let mut test_ctx = TestContext::default();
  test_ctx.sys_ctx().routines.halt::<Sequencing>();
  assert!(test_ctx.routine_halted::<Sequencing>());
}

#[test]
fn an_interval_waits_between_steps() {
  let mut h = Harness::new(routine![Step<1>, Step<2>, Step<3>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.step::<1>(ROOT_GROUP_NAME, true);
  h.step::<2>(ROOT_GROUP_NAME, true);
  h.step::<3>(ROOT_GROUP_NAME, true);

  h.start_with_interval(origin, Duration::from_millis(250));
  assert_eq!(h.log(), ["step 1 in root"]);
  h.tick(Duration::from_millis(200));
  assert_eq!(h.log(), ["step 1 in root"]);
  h.tick(Duration::from_millis(50));
  assert_eq!(h.log(), ["step 1 in root", "step 2 in root"]);

  // no wait after the last step
  h.tick(Duration::from_millis(250));
  assert_eq!(
    h.log(),
    [
      "step 1 in root",
      "step 2 in root",
      "step 3 in root",
      "completed"
    ]
  );
}

#[test]
fn skipped_participants_add_no_wait() {
  let mut h = Harness::new(routine![Step<1>, Toggled, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.step::<1>(ROOT_GROUP_NAME, true);
  h.spawn(
    ROOT_GROUP_NAME,
    Toggled {
      active: Rc::new(Cell::new(false)),
    },
  );
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start_with_interval(origin, Duration::from_millis(250));
  h.tick(Duration::from_millis(250));
  assert_eq!(h.log(), ["step 1 in root", "step 2 in root", "completed"]);
}

#[test]
fn the_origin_coming_back_doesnt_cut_the_wait_short() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin("player");
  h.step::<1>(ROOT_GROUP_NAME, true);
  h.step::<2>(ROOT_GROUP_NAME, true);

  h.start_with_interval(origin, Duration::from_millis(250));
  h.set_group_active("player", false);
  h.set_group_active("player", true);
  assert_eq!(h.log(), ["step 1 in root"]);

  h.tick(Duration::from_millis(250));
  assert_eq!(h.log(), ["step 1 in root", "step 2 in root", "completed"]);
}

#[test]
fn a_cancel_skips_the_step_in_progress_and_the_rest() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  h.step::<2>(ROOT_GROUP_NAME, true);

  let routine_id = h.start(origin);
  h.cancel(origin, routine_id);
  assert_eq!(h.log(), ["step 1 in root", "cancelled"]);
  assert!(!h.is_running());

  // the participant completing afterwards is ignored
  h.complete(first);
  assert_eq!(h.log(), ["step 1 in root", "cancelled"]);
}

#[test]
fn only_the_origin_can_cancel() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);

  let routine_id = h.start(origin);
  h.cancel(first, routine_id);
  assert!(h.is_running());

  h.complete(first);
  assert_eq!(h.log(), ["step 1 in root", "completed"]);
}

#[test]
fn a_cancel_ends_the_wait_between_steps() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  h.step::<1>(ROOT_GROUP_NAME, true);
  h.step::<2>(ROOT_GROUP_NAME, true);

  let routine_id = h.start_with_interval(origin, Duration::from_millis(250));
  h.cancel(origin, routine_id);
  h.tick(Duration::from_millis(250));
  assert_eq!(h.log(), ["step 1 in root", "cancelled"]);
}

#[test]
fn a_cancel_doesnt_wait_for_the_origin() {
  let mut h = Harness::new(routine![Step<1>, Step<2>]);
  let active = Rc::new(Cell::new(true));
  let origin = h.spawn(
    ROOT_GROUP_NAME,
    OriginToggled {
      log: h.log.clone(),
      active: active.clone(),
    },
  );
  let first = h.step::<1>(ROOT_GROUP_NAME, false);
  h.step::<2>(ROOT_GROUP_NAME, true);
  h.watcher(false);

  let routine_id = h.start(origin);
  active.set(false);
  h.complete(first);
  assert!(h.is_running(), "paused");

  h.cancel(origin, routine_id);
  assert!(!h.is_running());
  // the inactive origin doesn't hear it, but everyone else does
  assert_eq!(h.log(), ["saw started", "step 1 in root", "saw completed"]);
}

#[test]
fn a_cancel_with_an_old_id_does_nothing() {
  let mut h = Harness::new(routine![Step<1>]);
  let origin = h.origin(ROOT_GROUP_NAME);
  let first = h.step::<1>(ROOT_GROUP_NAME, false);

  let old_id = h.start(origin);
  h.complete(first);
  h.start(origin);
  h.cancel(origin, old_id);
  assert!(h.is_running());
  assert_eq!(h.log(), ["step 1 in root", "completed", "step 1 in root"]);
}
