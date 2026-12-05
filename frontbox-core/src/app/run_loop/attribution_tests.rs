//! What tracers are told caused what: each unit of work's record names the work it was queued during (`cause`) and
//! the system that queued it (`by`), and each trace names the work it happened during.

use std::cell::Cell;
use std::rc::Rc;

use super::*;
use crate::app::run_loop::test_support::*;

#[derive(serde::Serialize, Event)]
struct Answered;

#[derive(serde::Serialize, Event)]
struct Echoed;

#[derive(serde::Serialize, Event)]
struct First;

#[derive(serde::Serialize, Event)]
struct Second;

/// Answers each `Poke`, `First` and `Second` with `Answered`
struct Answerer;

impl System for Answerer {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Poke>() || event.is::<First>() || event.is::<Second>() {
      ctx.emit(Answered);
    }
  }
}

/// Answers each `Answered` with `Echoed`
struct Echoer;

impl System for Echoer {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Answered>() {
      ctx.emit(Echoed);
    }
  }
}

/// The records of work handled, and the traces, sent since the last call
fn received(traces: &mut TracerReceiver) -> (Vec<HandledWork>, Vec<Trace>) {
  let (mut work, mut sent) = (Vec::new(), Vec::new());
  for message in traces.messages() {
    match message {
      TracerMessage::WorkHandled(handled) => work.push(handled),
      TracerMessage::Trace(trace) => sent.push(trace),
    }
  }
  (work, sent)
}

/// The records of work that emitted an event whose type name ends with `name`
fn emitting<'a>(work: &'a [HandledWork], name: &str) -> Vec<&'a HandledWork> {
  work
    .iter()
    .filter(|work| {
      work.label == "EmitEvent"
        && work
          .type_name
          .is_some_and(|type_name| type_name.ends_with(name))
    })
    .collect()
}

fn ms(millis: u64) -> Duration {
  Duration::from_millis(millis)
}

#[test]
fn an_answer_is_caused_by_the_event_it_answers_and_names_the_answerer() {
  let (mut h, mut traces) = Harness::tracing();
  let answerer = h.spawn(Answerer);
  received(&mut traces);

  h.emit(Poke);

  let (work, _) = received(&mut traces);
  let [poke] = emitting(&work, "Poke")[..] else {
    panic!("one Poke was handled: {work:?}");
  };
  let [answer] = emitting(&work, "Answered")[..] else {
    panic!("one answer was handled: {work:?}");
  };
  assert_eq!(answer.cause, Some(poke.id));
  assert_eq!(answer.by, Some(answerer.id));
}

#[test]
fn a_message_from_outside_the_loop_is_a_root() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(Answerer);
  received(&mut traces);

  h.emit(Poke);

  let (work, _) = received(&mut traces);
  let poke = emitting(&work, "Poke")[0];
  assert_eq!((poke.cause, poke.by, poke.scheduled_by), (None, None, None));
}

#[test]
fn every_unit_of_work_has_its_own_id() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(Answerer);
  h.spawn(Echoer);
  received(&mut traces);

  h.emit(Poke);
  h.tick_by(ms(10));

  let (work, _) = received(&mut traces);
  let mut ids: Vec<u64> = work.iter().map(|work| work.id).collect();
  let count = ids.len();
  ids.sort();
  ids.dedup();
  assert_eq!(ids.len(), count);
  assert!(count >= 4, "Poke, Answered, Echoed and a tick: {work:?}");
}

#[derive(State, serde::Serialize, Default, Clone, PartialEq, Debug)]
struct Phase(u8);

/// Sets `Phase` on each `Poke`, to how many it has heard
#[derive(Default)]
struct Counter(u8);

impl System for Counter {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Poke>() {
      self.0 += 1;
      ctx.states.set(Phase(self.0));
    }
  }
}

#[test]
fn a_state_set_from_a_handler_is_traced_during_its_set_state_which_the_handled_event_caused() {
  let (mut h, mut traces) = Harness::tracing();
  let counter = h.spawn(Counter::default());
  received(&mut traces);

  h.emit(Poke);

  let (work, sent) = received(&mut traces);
  let poke = emitting(&work, "Poke")[0];
  let set_state = work
    .iter()
    .find(|work| work.label == "SetState")
    .expect("the state was set");
  assert_eq!(set_state.cause, Some(poke.id));
  assert_eq!(set_state.by, Some(counter.id));
  assert!(
    set_state
      .type_name
      .is_some_and(|name| name.ends_with("Phase"))
  );

  let change = sent
    .iter()
    .find(|trace| matches!(trace.event, TraceEvent::StateChange { .. }))
    .expect("the change was traced");
  assert_eq!(
    (change.work, change.system),
    (Some(set_state.id), Some(counter.id))
  );

  let changed = sent
    .iter()
    .find(|trace| matches!(trace.event, TraceEvent::Event { type_name, .. } if type_name.contains("StateChanged")))
    .expect("StateChanged went out");
  assert_eq!(changed.work, Some(set_state.id));
}

/// Answers `StateChanged` with `Answered`
struct StateWatcher;

impl System for StateWatcher {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<StateChanged<Phase>>() {
      ctx.emit(Answered);
    }
  }
}

#[test]
fn an_answer_to_a_state_change_is_caused_by_the_set_state() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(Counter::default());
  let watcher = h.spawn(StateWatcher);
  received(&mut traces);

  h.emit(Poke);

  let (work, _) = received(&mut traces);
  let set_state = work.iter().find(|work| work.label == "SetState").unwrap();
  let answer = emitting(&work, "Answered")[0];
  assert_eq!(
    (answer.cause, answer.by),
    (Some(set_state.id), Some(watcher.id))
  );
}

#[derive(serde::Serialize, Event)]
struct Tock;

/// On `Poke`, starts a timer that sends it `Tock` 50ms later, which it answers with `Answered`
struct Scheduler;

impl System for Scheduler {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Poke>() {
      ctx.timers.start(Tock, Timer::Once(ms(50)));
    } else if event.is::<Tock>() {
      ctx.emit(Answered);
    }
  }
}

#[test]
fn a_timer_firing_is_a_root_that_names_the_work_that_created_the_timer() {
  let (mut h, mut traces) = Harness::tracing();
  let scheduler = h.spawn(Scheduler);
  received(&mut traces);

  h.emit(Poke);
  h.tick_by(ms(60));

  let (work, _) = received(&mut traces);
  let poke = emitting(&work, "Poke")[0];
  let create = work
    .iter()
    .find(|work| work.label == "CreateTimer")
    .expect("the timer was created");
  assert_eq!(
    (create.cause, create.by),
    (Some(poke.id), Some(scheduler.id))
  );

  let fired = work
    .iter()
    .find(|work| work.label == "Timer")
    .expect("the timer fired");
  assert_eq!(fired.cause, None, "a firing is a root");
  assert_eq!(fired.by, Some(scheduler.id));
  assert_eq!(fired.scheduled_by, Some(create.id));

  let answer = emitting(&work, "Answered")[0];
  assert_eq!(
    (answer.cause, answer.by),
    (Some(fired.id), Some(scheduler.id))
  );
}

/// Calls `Callee::call` on each `Poke`
struct Caller;

impl System for Caller {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Poke>() {
      ctx
        .systems
        .with::<Callee, _>(|callee| callee.call(ctx.into()));
    }
  }
}

/// Emits `Answered` when called
#[derive(Default)]
struct Callee {
  handle: SystemHandle,
}

impl Callee {
  fn call(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    ctx.emit(Answered);
  }
}

impl System for Callee {
  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }
}

#[test]
fn what_a_system_does_when_called_directly_keeps_the_callers_cause_and_names_the_system_called() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(Caller);
  let callee = h.spawn(Callee::default());
  received(&mut traces);

  h.emit(Poke);

  let (work, _) = received(&mut traces);
  let poke = emitting(&work, "Poke")[0];
  let answer = emitting(&work, "Answered")[0];
  assert_eq!((answer.cause, answer.by), (Some(poke.id), Some(callee.id)));
}

#[test]
fn reactions_to_roots_queued_back_to_back_follow_their_own_root() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(Answerer);
  h.spawn(Echoer);
  received(&mut traces);

  // both are handled before either's answer, whose echoes come after both answers
  h.send(AppMessage::EmitEvent(None, EventBox::new(First)));
  h.send(AppMessage::EmitEvent(None, EventBox::new(Second)));
  h.settle();

  let (work, _) = received(&mut traces);
  let labels: Vec<_> = work
    .iter()
    .filter_map(|work| work.type_name)
    .map(|name| name.rsplit("::").next().unwrap())
    .collect();
  assert_eq!(
    labels,
    [
      "First", "Second", "Answered", "Answered", "Echoed", "Echoed"
    ]
  );

  let (first, second) = (emitting(&work, "First")[0], emitting(&work, "Second")[0]);
  let answers = emitting(&work, "Answered");
  let echoes = emitting(&work, "Echoed");
  assert_eq!(answers[0].cause, Some(first.id));
  assert_eq!(answers[1].cause, Some(second.id));
  assert_eq!(echoes[0].cause, Some(answers[0].id));
  assert_eq!(echoes[1].cause, Some(answers[1].id));
}

/// Emits `Answered` on its first tick
#[derive(Default)]
struct TickEmitter(bool);

impl System for TickEmitter {
  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    if !self.0 {
      self.0 = true;
      ctx.emit(Answered);
    }
  }
}

#[test]
fn a_tick_is_a_root_whose_emits_it_causes() {
  let (mut h, mut traces) = Harness::tracing();
  let emitter = h.spawn(TickEmitter::default());
  received(&mut traces);

  h.tick_by(ms(10));

  let (work, _) = received(&mut traces);
  let tick = work.iter().find(|work| work.label == "Tick").unwrap();
  assert_eq!((tick.cause, tick.by), (None, None));
  let answer = emitting(&work, "Answered")[0];
  assert_eq!((answer.cause, answer.by), (Some(tick.id), Some(emitter.id)));
}

/// Reports a status on each `Poke`
struct Reporter;

impl System for Reporter {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Poke>() {
      ctx.report_status(&1);
    }
  }
}

#[test]
fn a_trace_a_system_queues_is_attributed_to_the_work_and_system_that_queued_it() {
  let (mut h, mut traces) = Harness::tracing();
  let reporter = h.spawn(Reporter);
  received(&mut traces);

  h.emit(Poke);

  let (work, sent) = received(&mut traces);
  let poke = emitting(&work, "Poke")[0];
  let status = sent
    .iter()
    .find(|trace| matches!(trace.event, TraceEvent::SystemStatusReported { .. }))
    .unwrap();
  assert_eq!(
    (status.work, status.system),
    (Some(poke.id), Some(reporter.id))
  );
  assert!(
    work.iter().all(|work| work.label != "TracerEvent"),
    "passing a trace on isn't work of its own"
  );
}

/// Active while its flag is set
struct Toggled(Rc<Cell<bool>>);

impl System for Toggled {
  fn is_active(&self, _ctx: &SystemContext) -> bool {
    self.0.get()
  }
}

#[test]
fn an_event_names_the_systems_it_skipped_as_inactive() {
  let (mut h, mut traces) = Harness::tracing();
  let active = Rc::new(Cell::new(true));
  let toggled = h.spawn(Toggled(active.clone()));
  active.set(false);
  h.emit(Poke); // notices it's inactive
  received(&mut traces);

  h.emit(Poke);

  let (work, _) = received(&mut traces);
  assert_eq!(emitting(&work, "Poke")[0].skipped, [toggled.id]);
}

#[test]
fn every_handled_record_has_its_times() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(Answerer);
  received(&mut traces);
  h.tick_by(ms(1));
  h.emit(Poke);

  let (work, sent) = received(&mut traces);
  assert!(
    work
      .windows(2)
      .all(|pair| pair[0].loop_us <= pair[1].loop_us)
  );
  assert!(sent.iter().all(|trace| trace.work.is_some()));
}

static TURNS: std::sync::LazyLock<Config<u8>> =
  std::sync::LazyLock::new(|| Config::new("Turns", "", 3u8, Ranges::u8(1, 5)));

/// Sets `TURNS` on each `Poke`
struct ConfigSetter;

impl System for ConfigSetter {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<Poke>() {
      ctx.config.set(&TURNS, 5);
    }
  }
}

#[test]
fn a_config_change_is_caused_by_the_work_that_made_it() {
  let (mut h, mut traces) = Harness::tracing();
  h.spawn(ConfigSetter);
  received(&mut traces);

  h.emit(Poke);

  let (work, _) = received(&mut traces);
  let poke = emitting(&work, "Poke")[0];
  let changed = work
    .iter()
    .find(|work| work.label == "ConfigChanged")
    .expect("the change was queued");
  assert_eq!(changed.cause, Some(poke.id));
}
