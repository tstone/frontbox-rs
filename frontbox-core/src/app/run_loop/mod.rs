//! The app's main loop
//!
//! - `delivery`: handing events and handler calls to systems, respecting their activity
//! - `harness`: driving the loop synchronously, for tests (with the `testing` feature, or in this crate's tests)
//! - `lifecycle`: spawning, despawning, activating and deactivating systems and groups
//! - `switches`: switch state changes, from the machine or a tracer
//! - `timing`: ticks, the tick timer and timers

#[cfg(test)]
mod attribution_tests;
mod delivery;
#[cfg(any(test, feature = "testing"))]
pub(crate) mod harness;
mod lifecycle;
mod switches;
#[cfg(test)]
mod test_support;
mod timing;

use fast_protocol::SwitchState;
use std::any::TypeId;
use std::cell::RefCell;
use std::ops::ControlFlow;

use tokio::sync::{mpsc, watch};
use tokio::time::{Duration, Instant};

use crate::app::GroupsExt;
use crate::app::app_message::AppMessage::EmitEvent;
use crate::app::app_sender::{
  AppSender, AttributedSender, Attribution, QueuedMessage, next_work_id,
};
use crate::app::app_tracer::{AppTracer, HandledWork, TraceEvent};
use crate::metrics;
use crate::prelude::app_message::*;
use crate::prelude::app_tracer::*;
use crate::prelude::*;
use crate::systems::SystemContainer;
use crate::systems::routine::Routines;
use crate::systems::state::{clear_states_owned_by, set_state};

use delivery::cascade_activity;
use delivery::delivering;
pub(crate) use delivery::{
  apply_to_system, apply_to_systems, current_delivery, emit_event_to_origin, emit_event_to_others,
  is_system_active,
};

use delivery::emit_activity_changed;
use timing::{spawn_system_ticker, tick_delta};

/// The app's main loop. It owns the app state and every system, and handles the messages, ticks and tracer commands
/// that drive them, one at a time on a single task.
pub(crate) struct RunLoop {
  base: AppState,
  groups: Groups,
  app_sender: AppSender,
  tracers: TracerSenders,
  routines: Routines,
  machine_system_id: u64,
  /// The id of the work being handled, which what the loop sends meanwhile is attributed to
  work: Option<u64>,
  /// Systems an event skipped as inactive during the work being handled, for its record
  skipped: RefCell<Vec<u64>>,
}

impl RunLoop {
  fn new(
    base: AppState,
    app_sender: AppSender,
    tracers: TracerSenders,
    routines: Routines,
    machine_system_id: u64,
  ) -> Self {
    let mut groups = Groups::new();
    groups.insert(ROOT_GROUP, SystemGroup::new());

    Self {
      base,
      groups,
      app_sender,
      tracers,
      routines,
      machine_system_id,
      work: None,
      skipped: RefCell::default(),
    }
  }

  /// Spawn the initial systems and run until shut down. Returns what was asked to shut down.
  pub(crate) async fn run(
    base: AppState,
    initial_systems: Vec<SystemContainer>,
    app_tracers: Vec<Box<dyn AppTracer>>,
    app_sender: AppSender,
    mut app_receiver: mpsc::UnboundedReceiver<QueuedMessage>,
    mut tracer_ctl_receiver: mpsc::UnboundedReceiver<TracerControlEvent>,
    machine_system_id: u64,
    routines: Routines,
  ) -> ShutdownScope {
    let tracers = TracerSenders::new(app_tracers.iter().map(|tracer| tracer.sender()).collect());
    let mut run_loop = Self::new(
      base,
      app_sender.clone(),
      tracers,
      routines,
      machine_system_id,
    );

    for system in initial_systems {
      run_loop.spawn_system(system, None);
    }

    // saved with the other settings, and a machine shouldn't come up uncorrected because a comparison was left off
    run_loop.base.config.set(&COLOR_CORRECTION, true);

    let (tick_tx, mut tick_rx) = watch::channel(());
    spawn_system_ticker(run_loop.base.system_interval, tick_tx);
    run_loop.trace_configs();

    // listen for ctrl-c to trigger shutdown
    tokio::spawn(async move {
      tokio::signal::ctrl_c()
        .await
        .expect("failed to listen for ctrl-c");
      log::info!(target: "frontbox::run_loop", "Ctrl+C signal received.");
      let _ = app_sender.send(AppMessage::Shutdown(ShutdownScope::Process));
    });

    let mut metrics_flush = tokio::time::interval_at(
      tokio::time::Instant::now() + metrics::FLUSH_INTERVAL,
      metrics::FLUSH_INTERVAL,
    );

    log::info!(target: "frontbox::run_loop", "⟳ Run loop started.");
    let mut last_tick = Instant::now();

    let shutdown_scope = loop {
      tokio::select! {
        Some(queued) = app_receiver.recv() => {
          log::trace!(target: "frontbox::run_loop", "Run loop: AppMessage queue depth: {}", app_receiver.len());
          log::trace!(target: "frontbox::run_loop", "Run loop: Now handling {:?}", queued.message);

          if let ControlFlow::Break(scope) = run_loop.handle(queued, app_receiver.len()) {
            break scope;
          }
        }

        Ok(_) = tick_rx.changed() => {
          let now = Instant::now();
          let delta = tick_delta(now - last_tick, run_loop.base.system_interval);
          last_tick = now;
          run_loop.tick(delta, app_receiver.len());
        }

        _ = metrics_flush.tick() => {
          run_loop.base.metrics.flush();
        }

        Some(command) = tracer_ctl_receiver.recv() => {
          run_loop.handle_tracer_control(command, app_receiver.len());
        }
      }
    };

    run_loop.shutdown().await;
    shutdown_scope
  }

  /// Handle one queued message, with `queue_depth` more waiting behind it. Breaks when the message asks for a
  /// shutdown.
  fn handle(&mut self, queued: QueuedMessage, queue_depth: usize) -> ControlFlow<ShutdownScope> {
    let QueuedMessage {
      id,
      cause,
      by,
      message,
    } = queued;

    // a trace is attributed to what queued it, so passing it on isn't work of its own
    let message = match message {
      AppMessage::TracerEvent(event) => {
        self
          .tracers
          .send_attributed(event, Attribution { cause, by });
        return ControlFlow::Continue(());
      }
      message => message,
    };

    let work = HandledWork {
      cause,
      by,
      type_name: message.type_name(),
      queue_depth,
      ..HandledWork::new(id, message.label())
    };
    let started = self.begin_work(id, by);
    let flow = self.handle_message(message);
    self.end_work(started, work);
    flow
  }

  /// Start handling the work `id`, done for the system `by`: what's sent and traced from now on is attributed to it.
  /// Returns when it started.
  fn begin_work(&mut self, id: u64, by: Option<u64>) -> std::time::Instant {
    self.work = Some(id);
    self.tracers.attribute_to(Attribution {
      cause: Some(id),
      by,
    });
    self.base.config.set_work(Some(id));
    std::time::Instant::now()
  }

  /// Finish the work [`begin_work`](Self::begin_work) started, sending tracers its record
  fn end_work(&mut self, started: std::time::Instant, mut work: HandledWork) {
    let duration = started.elapsed().as_micros();
    if duration > 1000 {
      log::warn!(
        target: "frontbox::run_loop",
        "Run loop took {}μs to handle {} {}",
        duration,
        work.label,
        work.type_name.unwrap_or_default()
      );
    } else {
      log::trace!(target: "frontbox::run_loop", "Run loop: Took {}μs", duration);
    }

    work.skipped = std::mem::take(self.skipped.get_mut());
    self.tracers.work_handled(started, work);

    self.work = None;
    self.tracers.attribute_to(Attribution::default());
    self.base.config.set_work(None);
  }

  /// The loop's sender, attributing what it sends to the work being handled
  fn sender(&self) -> AttributedSender<'_> {
    self.app_sender.during(self.work)
  }

  fn handle_message(&mut self, message: AppMessage) -> ControlFlow<ShutdownScope> {
    match message {
      AppMessage::EmitEvent(sender, event_box) => {
        self.emit_event(sender, event_box);
      }
      AppMessage::EmitEventOriginFirst(origin, event_box) => {
        let skipped = emit_event_to_origin(
          origin,
          event_box,
          &self.groups,
          &self.base,
          self.sender(),
          &self.tracers,
        );
        self.skipped_inactive(skipped);
      }
      AppMessage::EmitEventToOthers(handled_by, event_box) => {
        let skipped = emit_event_to_others(
          handled_by,
          event_box,
          &self.groups,
          &self.base,
          self.sender(),
          &self.tracers,
        );
        self.skipped_inactive(skipped);
      }
      AppMessage::SwitchStateChange(id, state) => {
        self.switch_state_changed(Some(self.machine_system_id), id, state);
      }
      AppMessage::SyncSwitchStates(switch_states) => {
        self.base.switches.update_switch_states(switch_states);
      }
      AppMessage::MachineDisconnected => {
        self.emit_event(
          Some(self.machine_system_id),
          EventBox::new(MachineDisconnected),
        );
      }
      AppMessage::MachineReconnected(switch_states) => {
        // switches that changed while disconnected are taken as they are now, without events for the changes
        self.base.switches.update_switch_states(switch_states);
        self.emit_event(
          Some(self.machine_system_id),
          EventBox::new(MachineReconnected),
        );
      }
      AppMessage::ConfigChanged(key) => {
        self.base.config.save();
        self.emit_event(None, EventBox::new(ConfigChanged(key)));
      }
      AppMessage::DriverModeChange(driver_id, mode) => {
        self.base.drivers.set_mode(driver_id, mode.clone());
        self
          .tracers
          .send(TraceEvent::DriverModeChange { driver_id, mode });
      }
      AppMessage::Shutdown(scope) => {
        log::warn!(target: "frontbox::run_loop", "⏹️ Shutdown command received, shutting down...");
        return ControlFlow::Break(scope);
      }
      AppMessage::SpawnSystem(parent, system) => {
        self.spawn_child(parent, system, false);
      }
      AppMessage::SpawnPublicSystem(parent, system) => {
        self.spawn_child(parent, system, true);
      }
      // Routines hear about despawns and activity changes here, after the change, rather than through a message of
      // their own, so they see it in queue order: a system deactivated and then reactivated still ends a step.
      AppMessage::ReplaceSystem(handle, system) => {
        let despawned = self.replace_system(handle, system.to_system_container());
        self.activation_changed(&despawned);
      }
      AppMessage::DespawnSystem(handle) => {
        let despawned = self.despawn_system(handle, DespawnCause::Itself);
        self.activation_changed(&despawned);
      }
      AppMessage::ActivateChild(parent, child) => {
        if let Some(child) = self.child_of(parent, child, "activate") {
          let changed = self.set_system_enabled(child, true);
          self.activation_changed(&changed);
        }
      }
      AppMessage::DeactivateChild(parent, child) => {
        if let Some(child) = self.child_of(parent, child, "deactivate") {
          let changed = self.set_system_enabled(child, false);
          self.activation_changed(&changed);
        }
      }
      AppMessage::DespawnChild(parent, child) => {
        if let Some(child) = self.child_of(parent, child, "despawn") {
          let despawned = self.despawn_system(child, DespawnCause::Parent { id: parent.id });
          self.activation_changed(&despawned);
        }
      }
      AppMessage::CreateTimer(handle, timer_id, timer, signals) => {
        self.create_timer(handle, timer_id, timer, signals);
      }
      AppMessage::CancelTimer(handle, timer_id) => {
        self.cancel_timer(handle, timer_id);
      }
      AppMessage::SetTimerPaused(handle, timer_id, paused) => {
        self.set_timer_paused(handle, timer_id, paused);
      }
      AppMessage::StartRoutine(start) => {
        let (origin, type_id) = (start.origin, start.type_id);
        if let Some(started) = self.routines.start(start, &self.groups, &self.tracers) {
          // emitted here and the first step queued after it, so whatever its listeners emit lands first
          self.emit_event(Some(origin.id), started);
          let _ = self
            .sender()
            .by(origin.id)
            .send(AppMessage::BeginRoutine(type_id));
        }
      }
      AppMessage::CancelRoutine(handle, routine_id) => {
        self.routines.cancel(
          handle,
          routine_id,
          &self.groups,
          self.app_sender.during(self.work),
          &self.tracers,
        );
      }
      AppMessage::BeginRoutine(type_id) => {
        self.routines.begin(
          type_id,
          &self.groups,
          &self.base,
          self.app_sender.during(self.work),
          &self.tracers,
        );
      }
      AppMessage::CompleteRoutineStep(handle, type_id) => {
        self.routines.complete_step(
          handle,
          type_id,
          &self.groups,
          &self.base,
          self.app_sender.during(self.work),
          &self.tracers,
        );
      }
      AppMessage::HaltRoutine(handle, type_id) => {
        self.routines.halt(
          handle,
          type_id,
          &self.groups,
          &self.base,
          self.app_sender.during(self.work),
          &self.tracers,
        );
      }
      AppMessage::SystemActivityChanged(handle) => {
        self.activation_changed(&[handle]);
      }
      AppMessage::SetState(state) => {
        let (owner, name, value) = (
          state.owner,
          state.name,
          (state.to_json)(state.value.as_ref()),
        );
        if let Some(changed) = set_state(&mut self.groups, state) {
          self.tracers.send(TraceEvent::StateChange {
            name,
            value: Some(value),
          });
          self.emit_event(Some(owner.id), changed);
        }
      }
      // `handle` passes these on before they get here
      AppMessage::TracerEvent(event) => {
        self.tracers.send(event);
      }
    }

    ControlFlow::Continue(())
  }

  /// Handle a command from a tracer, with `queue_depth` messages waiting on the queue
  fn handle_tracer_control(&mut self, command: TracerControlEvent, queue_depth: usize) {
    let id = next_work_id();
    let work = HandledWork {
      queue_depth,
      ..HandledWork::new(id, command.label())
    };
    let started = self.begin_work(id, None);
    self.handle_tracer_command(command);
    self.end_work(started, work);
  }

  fn handle_tracer_command(&mut self, command: TracerControlEvent) {
    match command {
      TracerControlEvent::OpenSwitch { switch_id } => {
        if self
          .base
          .switches
          .is_closed_by_id(switch_id)
          .unwrap_or(false)
        {
          log::warn!(target: "frontbox::console", "Tracer forcibly opening switch {switch_id}...");
          self.switch_state_changed(None, switch_id, SwitchState::Open);
        }
      }
      TracerControlEvent::CloseSwitch { switch_id } => {
        if self.base.switches.is_open_by_id(switch_id).unwrap_or(false) {
          log::warn!(target: "frontbox::console", "Tracer forcibly closing switch {switch_id}...");
          self.switch_state_changed(None, switch_id, SwitchState::Closed);
        }
      }
      TracerControlEvent::SetConfig { key, value } => {
        // saved, emitted and applied to hardware through `AppMessage::ConfigChanged`, like a menu edit
        match self.base.config.set_by_key(&key, value) {
          Ok(()) => {
            log::info!(target: "frontbox::console", "Tracer set config '{key}' to {value:?}")
          }
          Err(err) => log::warn!(target: "frontbox::console", "Tracer couldn't set config: {err}"),
        }
      }
      TracerControlEvent::PlaySound(request) => {
        self.emit_event(None, EventBox::new(request));
      }
      TracerControlEvent::AuditionMusic(request) => {
        self.emit_event(None, EventBox::new(request));
      }
      TracerControlEvent::EndAudition => {
        self.emit_event(None, EventBox::new(MusicAuditionEnded));
      }
      TracerControlEvent::ReadPowerFilters => {
        self.emit_event(None, EventBox::new(PowerFilterReadRequested));
      }
    }
  }

  /// Despawn every system, then close the metrics store
  async fn shutdown(self) {
    self.despawn_all();

    // after despawning, so anything systems record on their way out is kept
    self.base.metrics.close().await;

    // wait a sec to allow systems to process shutdown event and clear timers, etc.
    tokio::time::sleep(Duration::from_millis(1500)).await;
  }

  /// Call `on_despawn` on every system, regardless of whether it was active, in reverse spawn order. The systems
  /// stay in place: the loop is about to end, so nothing else will be handed to them.
  fn despawn_all(&self) {
    for (key, group) in self.groups.iter().rev() {
      for cell in group.values().rev() {
        let mut system = cell.borrow_mut();
        let ctx = SystemContext::new(
          &self.base,
          SystemHandle::new(system.id(), *key),
          &self.groups,
          self.sender(),
        );
        system.catch_panic(|system| system.on_despawn(&ctx));
      }
    }
  }

  /// Tell routines that these systems were despawned or may have changed activity
  fn activation_changed(&mut self, handles: &[SystemHandle]) {
    self.routines.system_activation_changed(
      handles,
      &self.groups,
      &self.base,
      self.app_sender.during(self.work),
      &self.tracers,
    );
  }

  /// Tells tracers every config in use. Hardware configs are all known at boot, so they're listed even if nothing has
  /// read them yet; software configs join as they're first used.
  fn trace_configs(&self) {
    for (_, mode) in self.base.drivers.modes() {
      for config in mode.configs() {
        self.base.config.inspect(config);
      }
    }
    self.base.config.inspect(COLOR_CORRECTION.display());
    for correction in self.base.lights.corrections() {
      for config in correction.configs() {
        self.base.config.inspect(config);
      }
    }
    self.tracers.send(TraceEvent::ConfigsInUse {
      configs: self.base.config.views(),
    });
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::app::run_loop::test_support::*;

  #[test]
  fn a_shutdown_message_stops_the_loop() {
    let mut h = Harness::new();

    let flow = h.handle(AppMessage::Shutdown(ShutdownScope::OperatingSystem));

    assert_eq!(flow, ControlFlow::Break(ShutdownScope::OperatingSystem));
  }

  #[test]
  fn shutting_down_despawns_every_system_in_reverse_including_inactive_ones() {
    let mut h = Harness::new();
    let log = Log::default();
    let owner = h.spawn(Probe::<1>(log.clone()));
    h.spawn_group_of(owner, "group", vec![Probe::<2>(log.clone()).into()], false);
    h.spawn(Probe::<3>(log.clone()));
    log.take();

    h.despawn_all();

    // groups last spawned first, and within each group, systems last spawned first
    assert_eq!(log.take(), ["2 on_despawn", "3 on_despawn", "1 on_despawn"]);
  }

  #[test]
  fn a_config_change_is_broadcast() {
    let mut h = Harness::new();
    let heard = h.listen();

    h.send(AppMessage::ConfigChanged("volume"));
    h.settle();

    assert_eq!(heard.take(), [Heard::ConfigChanged("volume")]);
  }
}
