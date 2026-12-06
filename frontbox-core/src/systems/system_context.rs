use std::ops::Deref;

use crate::app::app_sender::AttributedSender;
use crate::prelude::app_message::ShutdownScope;
use crate::prelude::app_tracer::TraceEvent;
use crate::prelude::*;

/// # SystemContext
///
/// Each handler receives a reference to `SystemContext` which has both the `Context` and a reference to the `SystemHandle` of the current system. As this guide has shown, it's through Context that access several features is provided, including:
///
/// - Schedule timers
/// - Emit events
/// - Access hardware configuration and state
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # fn example(ctx: &SystemContext) {
/// let switches = &ctx.switches;
/// let drivers = &ctx.drivers;
/// let io_network = &ctx.io_network;
/// let exp_network = &ctx.exp_network;
/// # }
/// ```
///
/// The rest of what a system can do is grouped into namespaces, each acting as this system:
///
/// - `ctx.systems`: look up systems, and spawn, activate, deactivate, and despawn this system's children
/// - `ctx.timers`: schedule signals back to this system
/// - `ctx.routines`: start and take part in routines
/// - `ctx.states`: read and set states
/// - `ctx.drivers`: look up, configure, activate, and deactivate drivers
/// - `ctx.switches`: look up switches and their state, and configure how they report
/// - `ctx.lights`: look up lights, and set LEDs directly
///
/// **Important**: SystemContext is specific to the system it was given, and should not be shared to other systems.
pub struct SystemContext<'a> {
  handle: SystemHandle,
  ctx: ServiceContext<'a>,
  pub systems: ContextSystems<'a>,
  pub timers: ContextTimers<'a>,
  pub routines: ContextRoutines<'a>,
  pub states: ContextStates<'a>,
  pub slots: ContextSlots<'a>,
  pub drivers: ContextDrivers<'a>,
  pub switches: ContextSwitches<'a>,
  pub lights: ContextLights<'a>,
}

impl<'a> SystemContext<'a> {
  pub(crate) fn new(
    base: &'a AppState,
    handle: SystemHandle,
    groups: &'a Groups,
    app_sender: AttributedSender<'a>,
  ) -> Self {
    // what it sends names this system
    let ctx = ServiceContext::new(base, groups, app_sender.by(handle.id));
    Self {
      handle,
      ctx,
      systems: ContextSystems::new(handle, ctx),
      timers: ContextTimers::new(handle, ctx),
      routines: ContextRoutines::for_system(handle, ctx),
      states: ContextStates::new(handle, ctx),
      slots: ContextSlots::new(handle, ctx),
      drivers: ctx.drivers,
      switches: ctx.switches,
      lights: ctx.lights,
    }
  }

  /// Each system is automatically assigned an internal ID. This returns the ID for the current system. Pass this, not
  /// the handle or this context, to a public method of another system that needs to know who is calling it.
  pub fn id(&self) -> u64 {
    self.handle.id
  }

  /// The complete handle for the current system. A handle lets whoever holds it act as the system, so
  /// keep it to the system itself; see [`SystemHandle`].
  pub fn handle(&self) -> SystemHandle {
    self.handle
  }

  /// Dispatch an event to all other active systems
  pub fn emit<E: Event>(&self, event: E) {
    self.ctx.emit(self.id(), event);
  }

  /// Send this system's status to tracers, such as the console, which shows the latest on the system's page. Any value
  /// that serializes to JSON works, and only tracers see it: no system hears about it. Report when the status changes,
  /// rather than every tick, since each report is kept in the system's history.
  ///
  /// Nothing is serialized when no tracer is attached, but the value is still built, so pass a reference to what the
  /// system already has rather than building one to report.
  ///
  /// ```rust
  /// # use frontbox_core::prelude::*;
  /// #[derive(serde::Serialize)]
  /// struct Progress {
  ///   targets_hit: u8,
  ///   lit: bool,
  /// }
  ///
  /// # fn example(progress: &Progress, ctx: &SystemContext) {
  /// ctx.report_status(progress);
  /// # }
  /// ```
  ///
  /// This isn't one of the machine's states in `ctx.states`, which other systems read and hear about. To report only
  /// when the status changes, see [`StatusReporter`].
  pub fn report_status(&self, status: &impl serde::Serialize) {
    if !self.is_traced() {
      return;
    }
    match serde_json::to_value(status) {
      Ok(status) => self.ctx.trace(TraceEvent::SystemStatusReported {
        id: self.id(),
        status,
      }),
      Err(e) => {
        log::warn!(target: "frontbox::systems", "System {} reported a status that can't be serialized: {e}", self.id())
      }
    }
  }

  /// Each system that needs others, and what was found for each from where it is. See [`System::requires`].
  pub(crate) fn check_dependencies(&self) -> Vec<CheckedSystem> {
    self.ctx.check_dependencies()
  }

  /// Send something to tracers only
  pub(crate) fn trace(&self, event: TraceEvent) {
    self.ctx.trace(event);
  }

  /// The same context, for what's done while handling `work`, as a timer firing during a tick
  pub(crate) fn during_work(&self, work: u64) -> SystemContext<'a> {
    self.ctx.during_work(work).for_system(self.handle)
  }

  /// Whether a tracer is attached, so a reported status would be seen
  pub(crate) fn is_traced(&self) -> bool {
    self.ctx.base.traced
  }

  /// Unregisters drivers, clears the EXP network, and halts the framework
  pub fn shutdown(&self, scope: ShutdownScope) {
    self.ctx.shutdown(scope);
  }
}

impl Deref for SystemContext<'_> {
  type Target = AppState;

  fn deref(&self) -> &Self::Target {
    self.ctx.base
  }
}

impl<'a> Into<ServiceContext<'a>> for SystemContext<'a> {
  fn into(self) -> ServiceContext<'a> {
    self.ctx
  }
}

impl<'a, 'b> Into<&'b ServiceContext<'a>> for &'b SystemContext<'a> {
  fn into(self) -> &'b ServiceContext<'a> {
    &self.ctx
  }
}
