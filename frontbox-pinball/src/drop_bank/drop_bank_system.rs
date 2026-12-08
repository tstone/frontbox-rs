use std::any::type_name;
use std::marker::PhantomData;

use frontbox_core::prelude::*;

use crate::BallSearching;
use crate::drop_bank::{DropBankCleared, DropBankSwept, DropTargetHit};

/// A bank of drop targets: a switch for each target, closed while it's down, and a coil that raises them all.
///
/// ## Usage
/// A machine has a DropBankSystem per bank on the playfield, with `B` as a marker type for uniqueness.
///
/// ```rust,ignore
/// pub struct Left;
///
/// app.system(
///   DropBankSystem::<Left>::new([left_bank::TARGET1.name, left_bank::TARGET2.name], left_bank::COIL.name)
///     .sweep_window(Duration::from_millis(800)),
/// );
///
/// // in on_event
/// if let Some(hit) = event.downcast_ref::<DropTargetHit<Left>>() { /* hit.target */ }
/// ```
///
/// ## Events
/// - [`DropTargetHit<B>`] when a target goes down, naming it by its place in the list, from 0
/// - [`DropBankCleared<B>`] when every target is down
/// - [`DropBankSwept<B>`] when every target went down within the sweep window, timed from the first of them going down
///   with the rest still up. It follows `DropBankCleared`.
///
/// ## Reset
/// Once every target is down, the bank raises them after the reset delay (default 500ms), so they don't come up under
/// the ball. Any system can raise them sooner with [`Self::reset`].
///
/// ## Ball search
/// List it in the `BallSearching` routine to have it raise the targets during a search.
pub struct DropBankSystem<B> {
  handle: SystemHandle,
  /// For logs
  name: &'static str,
  targets: Vec<&'static str>,
  coil: &'static str,
  reset_delay: Duration,
  sweep_window: Duration,
  /// Running from the first target going down until the sweep window closes
  sweep_timer: Option<u64>,
  /// Running while the cleared bank waits to be raised
  reset_timer: Option<u64>,
  bank: PhantomData<fn() -> B>,
}

/// How long a sweep has by default, from the first target going down to the last
pub const DEFAULT_SWEEP_WINDOW: Duration = Duration::from_secs(1);

impl<B: 'static> DropBankSystem<B> {
  /// `targets` are the targets' switches, closed while each is down, and `coil` raises them all
  pub fn new(targets: impl IntoIterator<Item = &'static str>, coil: &'static str) -> Self {
    let name = type_name::<B>();
    Self {
      handle: SystemHandle::default(),
      name: name.rsplit("::").next().unwrap_or(name),
      targets: targets.into_iter().collect(),
      coil,
      reset_delay: Duration::from_millis(500),
      sweep_window: DEFAULT_SWEEP_WINDOW,
      sweep_timer: None,
      reset_timer: None,
      bank: PhantomData,
    }
  }

  /// How long the bank stays down once every target is, before it's raised (default 500ms)
  pub fn reset_delay(mut self, delay: Duration) -> Self {
    self.reset_delay = delay;
    self
  }

  /// How long a sweep has, from the first target going down to the last (default [`DEFAULT_SWEEP_WINDOW`])
  pub fn sweep_window(mut self, window: Duration) -> Self {
    self.sweep_window = window;
    self
  }

  /// Raise every target now
  pub fn reset(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    self.raise(ctx);
  }

  fn raise(&mut self, ctx: &SystemContext) {
    log::debug!(target: "frontbox::drop_bank", "Raising {} drop bank", self.name);
    ctx.timers.cancel(self.reset_timer.take());
    ctx.timers.cancel(self.sweep_timer.take());
    ctx.drivers.activate(self.coil, ActivationMode::Tap);
  }

  fn is_down(&self, target: &str, ctx: &SystemContext) -> bool {
    ctx.switches.is_closed(target).unwrap_or(false)
  }

  fn on_target_down(&mut self, target: usize, ctx: &SystemContext) {
    let down = self
      .targets
      .iter()
      .filter(|target| self.is_down(target, ctx))
      .count();
    log::info!(
      target: "frontbox::drop_bank",
      "{} drop target {} down ({} of {})",
      self.name,
      target,
      down,
      self.targets.len()
    );
    ctx.emit(DropTargetHit::<B>::new(target));

    // the first down with the rest up starts the sweep window
    if down == 1 {
      ctx.timers.cancel(self.sweep_timer.take());
      self.sweep_timer = Some(ctx.timers.start(
        DropBankSignal::<B>::new(Step::SweepWindowClosed),
        self.sweep_window.once(),
      ));
    }

    if down == self.targets.len() && self.reset_timer.is_none() {
      let swept = self.sweep_timer.is_some();
      ctx.timers.cancel(self.sweep_timer.take());
      log::info!(target: "frontbox::drop_bank", "{} drop bank cleared{}", self.name, if swept { " in a sweep" } else { "" });
      ctx.emit(DropBankCleared::<B>::new());
      if swept {
        ctx.emit(DropBankSwept::<B>::new());
      }
      self.reset_timer = Some(ctx.timers.start(
        DropBankSignal::<B>::new(Step::ResetDue),
        self.reset_delay.once(),
      ));
    }
  }

  fn on_signal(&mut self, step: Step, ctx: &SystemContext) {
    match step {
      Step::SweepWindowClosed => self.sweep_timer = None,
      Step::ResetDue => {
        self.reset_timer = None;
        self.raise(ctx);
      }
    }
  }
}

impl<B: 'static> System for DropBankSystem<B> {
  fn description() -> Option<&'static str> {
    Some("A bank of drop targets: notes each target going down, and the bank being cleared or swept, and raises them")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
    if routine.is::<BallSearching>() {
      self.raise(ctx);
      ctx.routines.complete_step::<BallSearching>();
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(event) = event.downcast_ref::<SwitchClosed>() {
      if let Some(target) = self.targets.iter().position(|t| *t == event.switch.name) {
        self.on_target_down(target, ctx);
      }
    } else if let Some(signal) = event.downcast_ref::<DropBankSignal<B>>() {
      self.on_signal(signal.step, ctx);
    }
  }
}

// -- Signals --

/// What the bank sends itself. Generic like the public events, so one bank doesn't act on another's.
#[derive(serde::Serialize, Event)]
struct DropBankSignal<B> {
  step: Step,
  #[serde(skip)]
  bank: PhantomData<fn() -> B>,
}

impl<B> DropBankSignal<B> {
  fn new(step: Step) -> Self {
    Self {
      step,
      bank: PhantomData,
    }
  }
}

#[derive(serde::Serialize, Clone, Copy)]
enum Step {
  /// Too long has passed since the first target went down for the bank to be swept
  SweepWindowClosed,
  /// The cleared bank has waited long enough, and is raised
  ResetDue,
}
