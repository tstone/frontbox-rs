use std::sync::atomic::{AtomicU64, Ordering};

use crate::prelude::*;

/// Notices every switch matched by a query being closed at the same time. It's a part for a system to own: the system
/// passes it every event it hears, and is told when the combo completes. `SwitchComboSystem` is a system that does
/// nothing else.
///
/// By default the combo completes the moment the last switch closes. Two optional constraints narrow that:
/// - `within`: every switch must close within the given window of the first one (e.g. a double flip)
/// - `held_for`: once complete, every switch must stay closed for the given duration (e.g. hold to quit)
///
/// With one switch and `held_for`, it's a held button.
///
/// The combo completes at most once per press: releasing any of the switches re-arms it, and when `within` is set
/// the window only restarts once every switch has been released.
///
/// ```ignore
/// struct MenuSystem {
///   open_hold: SwitchCombo,
/// }
///
/// impl MenuSystem {
///   fn new() -> Self {
///     Self { open_hold: SwitchCombo::new(SwitchQ::name("action")).held_for(Duration::from_secs(2)) }
///   }
/// }
///
/// impl System for MenuSystem {
///   fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
///     if self.open_hold.on_event(event, ctx) {
///       // held for 2 seconds
///     }
///   }
/// }
/// ```
///
/// Its timers are the owning system's, so it only hears them while that system is active.
pub struct SwitchCombo {
  /// Tells this combo's timers from those of the system's other combos
  id: u64,
  query: SwitchQ,
  /// The query resolved into a fixed list of names, the first time an event is heard
  switch_names: Option<Vec<&'static str>>,
  within: Option<Duration>,
  held_for: Option<Duration>,
  window_started: bool,
  window_timer: Option<u64>,
  hold_timer: Option<u64>,
  completed: bool,
}

impl SwitchCombo {
  pub fn new(switches: impl Into<SwitchQ>) -> Self {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    Self {
      id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
      query: switches.into(),
      switch_names: None,
      within: None,
      held_for: None,
      window_started: false,
      window_timer: None,
      hold_timer: None,
      completed: false,
    }
  }

  /// Every switch must close within `window` of the first one
  pub fn within(mut self, window: Duration) -> Self {
    self.within = Some(window);
    self
  }

  /// Every switch must stay closed for `duration` before the combo completes
  pub fn held_for(mut self, duration: Duration) -> Self {
    self.held_for = Some(duration);
    self
  }

  /// Pass every event the owning system hears. Returns whether the combo completed with this one.
  pub fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) -> bool {
    if let Some(event) = event.downcast_ref::<SwitchClosed>() {
      self.is_member(&event.switch, ctx) && self.on_member_closed(ctx)
    } else if let Some(event) = event.downcast_ref::<SwitchOpened>() {
      if self.is_member(&event.switch, ctx) {
        self.on_member_opened(ctx);
      }
      false
    } else if let Some(held) = event.downcast_ref::<Held>() {
      held.combo == self.id && self.on_held(ctx)
    } else if let Some(elapsed) = event.downcast_ref::<WindowElapsed>() {
      if elapsed.combo == self.id {
        self.window_timer = None;
      }
      false
    } else {
      false
    }
  }

  fn names(&mut self, ctx: &SystemContext) -> &[&'static str] {
    self.switch_names.get_or_insert_with(|| {
      let names = self.query.query_names(ctx.into());
      if names.is_empty() {
        log::warn!(target: "frontbox::switches", "Switch combo query {:?} matched no switches; it will never complete", self.query);
      }
      names
    })
  }

  fn is_member(&mut self, switch: &Switch, ctx: &SystemContext) -> bool {
    self.names(ctx).contains(&switch.name)
  }

  fn is_every_switch_closed(&mut self, ctx: &SystemContext) -> bool {
    self
      .names(ctx)
      .iter()
      .all(|name| ctx.switches.is_closed(name).unwrap_or(false))
  }

  fn is_every_switch_open(&mut self, ctx: &SystemContext) -> bool {
    !self
      .names(ctx)
      .iter()
      .any(|name| ctx.switches.is_closed(name).unwrap_or(false))
  }

  /// Returns whether the combo completed
  fn on_member_closed(&mut self, ctx: &SystemContext) -> bool {
    if let Some(window) = self.within
      && !self.window_started
    {
      self.window_started = true;
      let elapsed = WindowElapsed { combo: self.id };
      self.window_timer = Some(ctx.timers.start(elapsed, window.once()));
    }

    if self.completed || self.hold_timer.is_some() || !self.is_every_switch_closed(ctx) {
      return false;
    }

    // Too slow: the window ran out before the last switch closed
    if self.within.is_some() && self.window_timer.is_none() {
      return false;
    }

    match self.held_for {
      Some(duration) => {
        let held = Held { combo: self.id };
        self.hold_timer = Some(ctx.timers.start(held, duration.once()));
        false
      }
      None => {
        self.completed = true;
        true
      }
    }
  }

  fn on_member_opened(&mut self, ctx: &SystemContext) {
    self.completed = false;
    ctx.timers.cancel(self.hold_timer.take());

    if self.is_every_switch_open(ctx) {
      self.window_started = false;
      ctx.timers.cancel(self.window_timer.take());
    }
  }

  /// Returns whether the combo completed
  fn on_held(&mut self, ctx: &SystemContext) -> bool {
    self.hold_timer = None;
    self.completed = self.is_every_switch_closed(ctx);
    self.completed
  }
}

// -- Signals --

/// The switches of the combo with this id have been closed for its `held_for`
#[derive(serde::Serialize, Event)]
struct Held {
  combo: u64,
}

/// The `within` window of the combo with this id ran out
#[derive(serde::Serialize, Event)]
struct WindowElapsed {
  combo: u64,
}

#[cfg(test)]
mod tests {
  use super::*;

  const A: &str = "a";
  const B: &str = "b";

  struct Fixture {
    combo: SwitchCombo,
    ctx: TestContext,
    fired: usize,
    states: Vec<SwitchState>,
  }

  impl Fixture {
    fn spawn(configure: impl FnOnce(SwitchCombo) -> SwitchCombo) -> Self {
      let mut ctx = TestContext::default();
      for (id, name) in [A, B].into_iter().enumerate() {
        ctx.insert_switch(Switch {
          name,
          id,
          ..Default::default()
        });
      }
      let states = vec![SwitchState::Open, SwitchState::Open];
      ctx.update_switch_states(states.clone());

      Self {
        combo: configure(SwitchCombo::new(SwitchQ::names([A, B]))),
        ctx,
        fired: 0,
        states,
      }
    }

    fn set(&mut self, name: &'static str, closed: bool) {
      let switch = self.ctx.base.switches.by_name(name).unwrap().clone();
      self.states[switch.id] = if closed {
        SwitchState::Closed
      } else {
        SwitchState::Open
      };
      self.ctx.update_switch_states(self.states.clone());
      if closed {
        self.deliver(SwitchClosed::new(switch));
      } else {
        self.deliver(SwitchOpened::new(switch));
      }
    }

    fn deliver(&mut self, event: impl Event) {
      if self.combo.on_event(&event, &self.ctx.sys_ctx()) {
        self.fired += 1;
      }
    }

    fn held(&mut self) {
      self.deliver(Held {
        combo: self.combo.id,
      });
    }

    fn window_elapsed(&mut self) {
      self.deliver(WindowElapsed {
        combo: self.combo.id,
      });
    }

    fn fired(&self) -> usize {
      self.fired
    }
  }

  #[test]
  fn fires_when_all_closed() {
    let mut f = Fixture::spawn(|c| c);
    f.set(A, true);
    assert_eq!(f.fired(), 0);
    f.set(B, true);
    assert_eq!(f.fired(), 1);
  }

  #[test]
  fn fires_once_until_released() {
    let mut f = Fixture::spawn(|c| c);
    f.set(A, true);
    f.set(B, true);
    f.set(B, true);
    assert_eq!(f.fired(), 1);
    f.set(B, false);
    f.set(B, true);
    assert_eq!(f.fired(), 2);
  }

  #[test]
  fn within_window_fires() {
    let mut f = Fixture::spawn(|c| c.within(Duration::from_millis(250)));
    f.set(A, true);
    f.set(B, true);
    assert_eq!(f.fired(), 1);
  }

  #[test]
  fn outside_window_does_not_fire() {
    let mut f = Fixture::spawn(|c| c.within(Duration::from_millis(250)));
    f.set(A, true);
    f.window_elapsed();
    f.set(B, true);
    assert_eq!(f.fired(), 0);
  }

  #[test]
  fn window_restarts_after_full_release() {
    let mut f = Fixture::spawn(|c| c.within(Duration::from_millis(250)));
    f.set(A, true);
    f.window_elapsed();
    f.set(B, true);
    // Re-pressing one switch while the other is still held doesn't restart the window
    f.set(B, false);
    f.set(B, true);
    assert_eq!(f.fired(), 0);

    f.set(A, false);
    f.set(B, false);
    f.set(A, true);
    f.set(B, true);
    assert_eq!(f.fired(), 1);
  }

  #[test]
  fn held_fires_after_duration() {
    let mut f = Fixture::spawn(|c| c.held_for(Duration::from_millis(1250)));
    f.set(A, true);
    f.set(B, true);
    assert_eq!(f.fired(), 0);
    f.held();
    assert_eq!(f.fired(), 1);
  }

  #[test]
  fn held_released_early_does_not_fire() {
    let mut f = Fixture::spawn(|c| c.held_for(Duration::from_millis(1250)));
    f.set(A, true);
    f.set(B, true);
    f.set(A, false);
    f.held();
    assert_eq!(f.fired(), 0);
  }

  #[test]
  fn another_combos_timers_are_ignored() {
    let mut f = Fixture::spawn(|c| c.held_for(Duration::from_millis(1250)));
    f.set(A, true);
    f.set(B, true);
    f.deliver(Held {
      combo: f.combo.id + 1,
    });
    assert_eq!(f.fired(), 0);
    f.held();
    assert_eq!(f.fired(), 1);
  }
}
