use std::any::{Any, type_name};
use std::time::Duration;

use dyn_clone::DynClone;

use crate::prelude::*;

/// A `System` is a basic building block of Frontbox which responds to events, schedules timers, and takes part in routines.
///
/// The base system does not need to be thread safe (Send+Sync), though this can only be spun up at boot time.
/// Spawning systems dynamically during runtime requires the system to be Send+Sync. Some systems can be managed as others, or used as
/// templates. These additionally require `Clone`.
#[allow(unused)]
pub trait System: Any {
  /// Called when the system is first started up
  fn on_spawn(&mut self, ctx: &SystemContext) {}
  /// Called when the system is removed
  fn on_despawn(&mut self, ctx: &SystemContext) {}

  /// Called when the system is deactivated. This also includes if a parent group is deactivated (activation bubbles).
  /// [`SystemDeactivated`] is broadcast afterwards.
  fn on_deactivate(&mut self, ctx: &SystemContext) {}

  /// Called when the system is re-activated after being deactivated. This also includes if a parent group is
  /// re-activated (activation bubbles). [`SystemReactivated`] is broadcast afterwards.
  fn on_reactivate(&mut self, ctx: &SystemContext) {}

  /// On tick is called every system tick. `delta` is the real time measured since the previous tick
  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {}
  /// On render is called every system tick after on_tick, and is where rendering (LEDs, DMD, screen, etc.) should be handled since on_tick processed all state needed for rendering.
  fn on_render(&mut self, ctx: &SystemContext) {}

  /// Called when an event is emitted into the system (switch press, game state change, etc.)
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {}

  /// Called when this system's step comes up in a routine it's listed in. Call `ctx.routines.complete_step::<E>()` once the
  /// step is done, now or later. See [routines](crate::systems::routine)
  fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
    log::error!(
      target: "frontbox::routines",
      "{} is listed in a routine but doesn't implement `on_routine`; completing its step",
      type_name::<Self>()
    );
    ctx
      .routines
      .complete_step_by_type_id(routine.as_any().type_id());
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    true
  }

  /// One sentence on what the system is for, shown in the console. Written for someone running the machine and
  /// wondering why it's there, rather than for someone reading its code.
  ///
  /// ```rust,ignore
  /// impl System for TroughSystem {
  ///   fn description() -> Option<&'static str> {
  ///     Some("Counts the balls in the trough and ejects them into the shooter lane")
  ///   }
  /// }
  /// ```
  fn description() -> Option<&'static str>
  where
    Self: Sized,
  {
    None
  }

  /// The traits this system can be looked up by, besides its own type, with `ctx.systems.get_dyn::<dyn Trait>()`.
  /// Lets callers reach whichever implementation the app added, without knowing which one it is.
  ///
  /// ```rust,ignore
  /// impl System for StandardBallManager {
  ///   fn provides(provides: &mut Provides<Self>) {
  ///     provides.add::<dyn BallManager>(|s| s);
  ///   }
  /// }
  /// ```
  fn provides(provides: &mut Provides<Self>)
  where
    Self: Sized,
  {
  }

  /// The systems this one needs to work, each found from where it is, as `ctx.systems.get` would find it. Once
  /// systems have spawned, any that's missing is logged as an error, listed in the `MissingDependencies` state, and
  /// shown on the system's page in the console.
  ///
  /// ```rust,ignore
  /// impl System for OperatorMenuSystem {
  ///   fn requires(requires: &mut Requires<Self>) {
  ///     requires.system::<CoinDoorSystem>();
  ///   }
  /// }
  /// ```
  fn requires(requires: &mut Requires<Self>)
  where
    Self: Sized,
  {
  }
}

/// A system which can be spawned dynamically during runtime.
pub trait SpawnableSystem: System + Send + Sync {
  fn as_system(&mut self) -> &mut dyn System;
}

impl<T: System + Send + Sync> SpawnableSystem for T {
  fn as_system(&mut self) -> &mut dyn System {
    self
  }
}

impl System for Box<dyn SpawnableSystem> {
  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.as_system().on_spawn(ctx);
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    self.as_system().on_despawn(ctx);
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    self.as_system().on_tick(delta, ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    self.as_system().on_event(event, ctx);
  }
}

/// A system which can be spawned dynamically during runtime and cloned (used as a template). Typically systems that implement game modes which are cloned, one per user, implement this.
pub trait ChildSystem: System + Send + Sync + DynClone {
  fn as_system(&mut self) -> &mut dyn System;
}

impl System for Box<dyn ChildSystem> {
  fn on_spawn(&mut self, ctx: &SystemContext) {
    <dyn ChildSystem>::as_system(self).on_spawn(ctx);
  }

  fn on_despawn(&mut self, ctx: &SystemContext) {
    <dyn ChildSystem>::as_system(self).on_despawn(ctx);
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    <dyn ChildSystem>::as_system(self).on_tick(delta, ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    <dyn ChildSystem>::as_system(self).on_event(event, ctx);
  }
}

impl<T: System + Send + Sync> ChildSystem for T
where
  T: Clone,
{
  fn as_system(&mut self) -> &mut dyn System {
    self
  }
}

dyn_clone::clone_trait_object!(ChildSystem);
