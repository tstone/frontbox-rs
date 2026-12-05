use super::*;

impl RunLoop {
  pub(super) fn emit_event(&self, sender: Option<u64>, event_box: EventBox) {
    // notify any monitoring tracers
    self.tracers.send_lazy(|| TraceEvent::Event {
      type_name: event_box.type_name,
      event: event_box.try_json(),
      sender,
    });

    let skipped = delivering(event_box.type_name, || {
      apply_to_systems(
        &self.groups,
        &self.base,
        self.sender(),
        &self.tracers,
        |system, ctx| {
          system.on_event(event_box.event.as_ref(), ctx);
        },
      )
    });
    self.skipped_inactive(skipped);
  }

  /// Note systems an event skipped as inactive, for the record of the work being handled
  pub(super) fn skipped_inactive(&self, skipped: Vec<u64>) {
    if !skipped.is_empty() {
      self.skipped.borrow_mut().extend(skipped);
    }
  }
}

thread_local! {
  /// What's being delivered right now (an event's type name, or "tick"), for saying when a system's own `is_active`
  /// change was noticed. The run loop runs on one thread, so this is the loop's.
  static DELIVERING: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Run `f` while delivering `what`
pub(crate) fn delivering<T>(what: &'static str, f: impl FnOnce() -> T) -> T {
  let before = DELIVERING.replace(Some(what));
  let result = f();
  DELIVERING.set(before);
  result
}

/// What's being delivered right now, if anything. See [`ActivityCause::IsActive`].
pub(crate) fn current_delivery() -> Option<&'static str> {
  DELIVERING.get()
}

/// Find and apply the closure to the system. Returns None if not found or inactive.
pub(crate) fn apply_to_system<F, T>(
  handle: SystemHandle,
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
  mut handler: F,
) -> Option<T>
where
  F: FnMut(&mut SystemContainer, &SystemContext) -> T,
{
  let mut result: Option<T> = None;

  if groups
    .get(&handle.group)
    .is_some_and(SystemGroup::is_active)
    && let Some(mut system) = groups.system(handle)
    && !system.is_faulted()
  {
    let ctx = SystemContext::new(base, handle, groups, app_sender);
    result = system.retire_on_panic(&ctx, |system| {
      if handle_active(system, &ctx, groups, base, app_sender, tracer_txs) {
        Some(handler(system, &ctx))
      } else {
        log::trace!(target: "frontbox::systems::delivery", "System {} is inactive, skipping", system.id());
        None
      }
    })
    .flatten();
  }

  result
}

/// Whether the system exists and is active, in an active group. Like any check of activity, this fires the system's
/// deactivate/reactivate handlers if its activity changed since it was last checked.
pub(crate) fn is_system_active(
  handle: SystemHandle,
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
) -> bool {
  apply_to_system(handle, groups, base, app_sender, tracer_txs, |_, _| ()).is_some()
}

/// Apply the given closure to all systems, including those within groups, respecting handle_active. Returns the ids of
/// systems skipped as inactive in active groups, when a tracer is attached to see them.
pub(crate) fn apply_to_systems<F>(
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
  mut handler: F,
) -> Vec<u64>
where
  F: FnMut(&mut SystemContainer, &SystemContext),
{
  let traced = tracer_txs.is_attached();
  let mut skipped = Vec::new();
  for (key, group) in groups {
    if group.is_active() {
      for cell in group.values() {
        let mut system = cell.borrow_mut();
        if system.is_faulted() {
          continue;
        }
        let handle = SystemHandle::new(system.id(), *key);
        let ctx = SystemContext::new(base, handle, groups, app_sender);
        system.retire_on_panic(&ctx, |system| {
          if handle_active(system, &ctx, groups, base, app_sender, tracer_txs) {
            handler(system, &ctx);
          } else {
            log::trace!(target: "frontbox::systems::delivery", "System {} is inactive, skipping", system.id());
            if traced {
              skipped.push(system.id());
            }
          }
        });
      }
    }
  }
  skipped
}

/// The first part of `EmitEventOriginFirst`: traces the event, hands it to the origin, and queues the rest of the
/// broadcast behind whatever the origin queued in response. Returns the origin's id if it was skipped as inactive,
/// when a tracer is attached to see it.
pub(crate) fn emit_event_to_origin(
  origin: SystemHandle,
  event_box: EventBox,
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
) -> Vec<u64> {
  tracer_txs.send_lazy(|| TraceEvent::Event {
    type_name: event_box.type_name,
    event: event_box.try_json(),
    sender: Some(origin.id),
  });

  let delivered = delivering(event_box.type_name, || {
    apply_to_system(
      origin,
      groups,
      base,
      app_sender,
      tracer_txs,
      |system, ctx| {
        system.on_event(event_box.event.as_ref(), ctx);
      },
    )
  });
  // the rest of the broadcast continues for the origin
  let _ = app_sender
    .by(origin.id)
    .send(AppMessage::EmitEventToOthers(origin, event_box));

  let skipped = delivered.is_none()
    && tracer_txs.is_attached()
    && groups
      .get(&origin.group)
      .is_some_and(SystemGroup::is_active)
    && groups
      .system(origin)
      .is_some_and(|system| !system.is_faulted());
  if skipped { vec![origin.id] } else { Vec::new() }
}

/// The rest of `EmitEventOriginFirst`: broadcasts to every system but the origin, which already handled the event.
/// Returns the systems skipped as inactive, as [`apply_to_systems`] does.
pub(crate) fn emit_event_to_others(
  handled_by: SystemHandle,
  event_box: EventBox,
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
) -> Vec<u64> {
  delivering(event_box.type_name, || {
    apply_to_systems(groups, base, app_sender, tracer_txs, |system, ctx| {
      if ctx.handle() != handled_by {
        system.on_event(event_box.event.as_ref(), ctx);
      }
    })
  })
}

/// Whether the system is active, firing its deactivate/reactivate handler and broadcasting the change if its activity
/// changed since it was last checked. A change reaches its children too.
fn handle_active(
  system: &mut SystemContainer,
  ctx: &SystemContext,
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
) -> bool {
  let check = system.handle_active(ctx, tracer_txs);
  if check.changed {
    emit_activity_changed(ctx.handle(), check.active, app_sender);
    // routines hear about the system itself through `handle_active`
    for child in cascade_activity(
      ctx.handle(),
      check.active,
      ctx.id(),
      groups,
      base,
      app_sender,
      tracer_txs,
    ) {
      let _ = app_sender.send(AppMessage::SystemActivityChanged(child));
    }
  }
  check.active
}

/// The system became active, or stopped being active: its children follow, and theirs in turn. Each child is active
/// only while its parent is, its parent lets it be, and its own `is_active` says so. Returns the descendants whose
/// activity changed, after firing their handlers and broadcasting the change.
pub(crate) fn cascade_activity(
  owner: SystemHandle,
  active: bool,
  // the system where the change started, for tracing
  origin: u64,
  groups: &Groups,
  base: &AppState,
  app_sender: AttributedSender<'_>,
  tracer_txs: &TracerSenders,
) -> Vec<SystemHandle> {
  let Some(key) = groups.children_group(owner) else {
    return Vec::new();
  };
  let group = &groups[&key];
  if group.is_active() == active {
    return Vec::new();
  }
  group.set_active(active);

  let mut changed = Vec::new();
  for handle in groups.handles_in(key) {
    let Some(mut system) = groups.system(handle) else {
      continue;
    };
    if system.is_faulted() {
      continue;
    }
    let ctx = SystemContext::new(base, handle, groups, app_sender);
    let check = system.retire_on_panic(&ctx, |system| {
      system.check_activity(
        active,
        ActivityCause::Ancestor { id: origin },
        &ctx,
        tracer_txs,
      )
    });
    drop(system);

    if let Some(check) = check
      && check.changed
    {
      emit_activity_changed(handle, check.active, app_sender);
      changed.push(handle);
      changed.extend(cascade_activity(
        handle,
        check.active,
        origin,
        groups,
        base,
        app_sender,
        tracer_txs,
      ));
    }
  }
  changed
}

/// Broadcast [`SystemReactivated`] or [`SystemDeactivated`], once the system's own handler has run
pub(super) fn emit_activity_changed(
  handle: SystemHandle,
  active: bool,
  app_sender: AttributedSender<'_>,
) {
  let event = if active {
    EventBox::new(SystemReactivated::new(handle.id))
  } else {
    EventBox::new(SystemDeactivated::new(handle.id))
  };
  let _ = app_sender.send(EmitEvent(None, event));
}

#[cfg(test)]
mod tests {
  use std::cell::{Cell, RefCell};
  use std::rc::Rc;

  use super::*;
  use crate::app::run_loop::test_support::*;

  #[test]
  fn an_event_reaches_every_active_system_in_every_active_group() {
    let mut h = Harness::new();
    let log = Log::default();
    let owner = h.spawn(Probe::<1>(log.clone()));
    h.spawn_group_of(owner, "group", vec![Probe::<2>(log.clone()).into()], true);
    log.take();

    h.emit(Poke);

    assert_eq!(log.take(), ["1 heard Poke", "2 heard Poke"]);
  }

  #[test]
  fn an_event_skips_systems_in_an_inactive_group() {
    let mut h = Harness::new();
    let log = Log::default();
    let owner = h.spawn(Owner::<1>);
    h.spawn_group_of(owner, "group", vec![Probe::<1>(log.clone()).into()], false);
    log.take();

    h.emit(Poke);

    assert_eq!(log.take(), Vec::<String>::new());
  }

  /// Active while its flag is set. Counts the `Poke`s it hears.
  struct Toggled {
    active: Rc<Cell<bool>>,
    pokes: Rc<Cell<u32>>,
  }

  impl System for Toggled {
    fn is_active(&self, _ctx: &SystemContext) -> bool {
      self.active.get()
    }

    fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
      if event.is::<Poke>() {
        self.pokes.set(self.pokes.get() + 1);
      }
    }
  }

  /// Only the activity changes among what was heard
  fn activity(heard: Vec<Heard>) -> Vec<Heard> {
    heard
      .into_iter()
      .filter(|heard| matches!(heard, Heard::Deactivated(_) | Heard::Reactivated(_)))
      .collect()
  }

  #[test]
  fn a_system_changing_its_own_activity_is_broadcast_once() {
    let mut h = Harness::new();
    let heard = h.listen();
    let (active, pokes) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
    let id = h
      .spawn(Toggled {
        active: active.clone(),
        pokes: pokes.clone(),
      })
      .id;

    h.emit(Poke);
    assert_eq!(activity(heard.take()), []);

    active.set(false);
    h.emit(Poke);
    h.emit(Poke);
    assert_eq!(activity(heard.take()), [Heard::Deactivated(id)]);
    assert_eq!(pokes.get(), 1, "it doesn't hear events while inactive");

    active.set(true);
    h.emit(Poke);
    assert_eq!(activity(heard.take()), [Heard::Reactivated(id)]);
    assert_eq!(pokes.get(), 2);
  }

  #[derive(serde::Serialize, Event)]
  struct Answered;

  /// Answers each `Poke` with `Answered`, counting the `Poke`s it hears
  struct Answerer(Rc<Cell<u32>>);

  impl System for Answerer {
    fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
      if event.is::<Poke>() {
        self.0.set(self.0.get() + 1);
        ctx.emit(Answered);
      }
    }
  }

  #[test]
  fn an_origin_first_event_reaches_the_origin_and_its_answer_goes_out_before_the_event() {
    let mut h = Harness::new();
    let heard = h.listen();
    let pokes = Rc::new(Cell::new(0));
    let origin = h.spawn(Answerer(pokes.clone()));
    heard.take();

    h.send(AppMessage::EmitEventOriginFirst(
      origin,
      EventBox::new(Poke),
    ));
    h.settle();

    // the listener was spawned first, but hears the origin's answer before the event itself
    assert_eq!(heard.take(), [Heard::Other, Heard::Poke]);
    assert_eq!(pokes.get(), 1, "the origin hears it once");
  }

  /// Reports how many `Poke`s it has heard, on each one
  #[derive(Default)]
  struct Reporter {
    pokes: u32,
  }

  impl System for Reporter {
    fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
      if event.is::<Poke>() {
        self.pokes += 1;
        ctx.report_status(&serde_json::json!({ "pokes": self.pokes }));
      }
    }
  }

  #[test]
  fn a_reported_status_reaches_tracers_with_the_reporter() {
    let (mut h, mut traces) = Harness::tracing();
    let reporter = h.spawn(Reporter::default());

    h.emit(Poke);
    h.emit(Poke);

    let reports: Vec<_> = traces
      .events()
      .into_iter()
      .filter_map(|trace| match trace {
        TraceEvent::SystemStatusReported { id, status } => Some((id, status)),
        _ => None,
      })
      .collect();
    assert_eq!(
      reports,
      [
        (reporter.id, serde_json::json!({ "pokes": 1 })),
        (reporter.id, serde_json::json!({ "pokes": 2 })),
      ]
    );
  }

  /// Reports every second `Poke` it has heard, on each one, through a `StatusReporter`
  #[derive(Default)]
  struct PairReporter {
    pokes: u32,
    reported: StatusReporter<u32>,
  }

  impl System for PairReporter {
    fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
      if event.is::<Poke>() {
        self.pokes += 1;
        let pairs = self.pokes / 2;
        self.reported.report(ctx, || pairs);
      }
    }
  }

  #[test]
  fn a_status_reporter_only_reports_changes() {
    let (mut h, mut traces) = Harness::tracing();
    h.spawn(PairReporter::default());

    for _ in 0..4 {
      h.emit(Poke);
    }

    let reports: Vec<_> = traces
      .events()
      .into_iter()
      .filter_map(|trace| match trace {
        TraceEvent::SystemStatusReported { status, .. } => Some(status),
        _ => None,
      })
      .collect();
    assert_eq!(reports, [0, 1, 2].map(|pairs| serde_json::json!(pairs)));
  }

  /// Records, on each `Poke`, whether it could look itself up
  struct SelfLookup(Rc<RefCell<Vec<bool>>>);

  impl System for SelfLookup {
    fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
      if event.is::<Poke>() {
        let found = ctx.systems.get::<SelfLookup>().is_some();
        self.0.borrow_mut().push(found);
      }
    }
  }

  /// Calls into `Callee`, which looks this system up again
  struct Caller;

  impl System for Caller {
    fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
      if event.is::<Poke>() {
        ctx
          .systems
          .with::<Callee, _>(|callee| callee.call_back(ctx.into()));
      }
    }
  }

  struct Callee {
    handle: SystemHandle,
    found_caller: Rc<RefCell<Vec<bool>>>,
  }

  impl Callee {
    fn call_back(&mut self, ctx: &ServiceContext) {
      let ctx = ctx.for_system(self.handle);
      let found = ctx.systems.get::<Caller>().is_some();
      self.found_caller.borrow_mut().push(found);
    }
  }

  impl System for Callee {
    fn on_spawn(&mut self, ctx: &SystemContext) {
      self.handle = ctx.handle();
    }
  }

  #[test]
  fn a_system_looking_itself_up_gets_none() {
    let mut h = Harness::new();
    let found = Rc::new(RefCell::new(Vec::new()));
    h.spawn(SelfLookup(found.clone()));

    h.emit(Poke);

    assert_eq!(*found.borrow(), vec![false]);
  }

  #[test]
  fn a_lookup_that_closes_a_cycle_gets_none() {
    let mut h = Harness::new();
    let found = Rc::new(RefCell::new(Vec::new()));
    h.spawn(Caller);
    h.spawn(Callee {
      handle: SystemHandle::default(),
      found_caller: found.clone(),
    });

    h.emit(Poke);

    assert_eq!(*found.borrow(), vec![false]);
  }

  /// Panics on `Poke`
  struct Panicky;

  impl System for Panicky {
    fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
      if event.is::<Poke>() {
        panic!("poked");
      }
    }
  }

  #[test]
  fn a_panicking_system_is_despawned_and_the_rest_carry_on() {
    let mut h = Harness::new();
    let heard = h.listen();
    let log = Log::default();
    let panicky = h.spawn(Panicky);
    h.spawn(Probe::<1>(log.clone()));
    log.take();

    // both are handled before the despawn the first one queues
    h.send(AppMessage::EmitEvent(None, EventBox::new(Poke)));
    h.send(AppMessage::EmitEvent(None, EventBox::new(Poke)));
    h.settle();

    assert!(!h.is_running(panicky));
    assert_eq!(
      log.take(),
      ["1 heard Poke", "1 heard Poke"],
      "systems after it still hear both"
    );
    let despawns = heard
      .take()
      .into_iter()
      .filter(|heard| *heard == Heard::Despawned(panicky.id))
      .count();
    assert_eq!(
      despawns, 1,
      "it's skipped once faulted, so it panics and is despawned only once"
    );
  }
}
