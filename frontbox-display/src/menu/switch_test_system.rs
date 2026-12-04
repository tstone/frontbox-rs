use frontbox_core::prelude::*;

use crate::menu::MenuSwitches;

/// A switch test: while it runs, it reports each switch that closes or opens, so an operator can press switches by
/// hand and see that each one is wired and working. It's a tool started from the operator menu, which it takes the
/// [`MachineProgram`] slot over from. The menu's back button ends it, and gives the slot back, so that's the one switch
/// it doesn't report.
///
/// It keeps running if the coin door closes, and still ends with the back button.
///
/// It draws nothing: [`view`](Self::view) says what to show, and
/// [`SwitchTestScreenSystem`](crate::menu::SwitchTestScreenSystem) shows it.
///
/// ```rust,ignore
/// app.system(SwitchTestSystem::new(switches));
/// app.system(SwitchTestScreenSystem::new());
///
/// MenuSection::new("Tests").action("Switch Test", |ctx| {
///   ctx.systems.with::<SwitchTestSystem, _>(|test| test.start(ctx.into()));
/// })
/// ```
pub struct SwitchTestSystem {
  handle: SystemHandle,
  /// The menu's buttons: back ends the test, and select is what started it
  switches: MenuSwitches,
  /// The select button is still down from the press that started the test. It isn't reported until it's let go.
  select_held_from_start: bool,
  /// It holds the slot
  running: bool,
  /// The switch that changed last, since the test started
  last: Option<SwitchChange>,
  /// How many changes there have been since the test started
  changes: u32,
}

impl SwitchTestSystem {
  /// A switch test run with the menu's buttons
  pub fn new(switches: MenuSwitches) -> Self {
    Self {
      handle: SystemHandle::default(),
      switches,
      select_held_from_start: false,
      running: false,
      last: None,
      changes: 0,
    }
  }

  /// Starts the test, taking over from whatever the machine is running until the back button ends it
  pub fn start(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    log::info!(target: "frontbox::switches", "Switch test started");
    ctx.slots.take_over::<MachineProgram>();
    self.running = true;
    self.last = None;
    self.changes = 0;
    self.select_held_from_start = ctx
      .switches
      .is_closed(self.switches.select_btn)
      .unwrap_or(false);
  }

  /// What the test shows, or `None` while it isn't running
  pub fn view(&self) -> Option<SwitchTestView> {
    self.running.then_some(SwitchTestView {
      last: self.last,
      changes: self.changes,
    })
  }

  fn changed(&mut self, switch: &Switch, closed: bool) {
    log::info!(
      target: "frontbox::switches",
      "{} {}",
      switch.name,
      if closed { "closed" } else { "opened" }
    );
    self.last = Some(SwitchChange {
      name: switch.name,
      closed,
    });
    self.changes += 1;
  }
}

impl System for SwitchTestSystem {
  fn description() -> Option<&'static str> {
    Some("Reports each switch that changes, while an operator runs the switch test")
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.slots.holds::<MachineProgram>()
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  /// Something took the slot over from the test
  fn on_deactivate(&mut self, _ctx: &SystemContext) {
    self.running = false;
  }

  fn on_reactivate(&mut self, _ctx: &SystemContext) {
    self.running = true;
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    let (switch, closed) = if let Some(event) = event.downcast_ref::<SwitchClosed>() {
      (&event.switch, true)
    } else if let Some(event) = event.downcast_ref::<SwitchOpened>() {
      (&event.switch, false)
    } else {
      return;
    };
    if self.select_held_from_start && switch.name == self.switches.select_btn {
      // the menu took that press
      self.select_held_from_start = closed;
      return;
    }
    if switch.name != self.switches.back_btn {
      self.changed(switch, closed);
    } else if closed {
      log::info!(target: "frontbox::switches", "Switch test ended");
      self.running = false;
      ctx.slots.release::<MachineProgram>();
    }
  }
}

/// What a running switch test shows, from [`SwitchTestSystem::view`]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchTestView {
  /// The switch that changed last. `None` until one does.
  pub last: Option<SwitchChange>,
  /// How many changes there have been since the test started
  pub changes: u32,
}

/// A switch closing or opening
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchChange {
  /// The switch's name
  pub name: &'static str,
  /// Whether it closed. It opened otherwise.
  pub closed: bool,
}

#[cfg(test)]
mod tests {
  use super::*;

  const SWITCHES: MenuSwitches = MenuSwitches {
    coin_door: "door",
    back_btn: "back",
    select_btn: "select",
    inc_btn: "inc",
    dec_btn: "dec",
  };

  fn closed(name: &'static str) -> SwitchClosed {
    SwitchClosed::new(Switch {
      name,
      ..Default::default()
    })
  }

  fn opened(name: &'static str) -> SwitchOpened {
    SwitchOpened::new(Switch {
      name,
      ..Default::default()
    })
  }

  /// A test that was started, and a context to act as it
  fn started() -> (TestContext, SystemHandle) {
    let mut context = TestContext::default();
    let handle = context.insert_system(SwitchTestSystem::new(SWITCHES));
    let ctx = context.svc_ctx().for_system(handle);
    let mut test = ctx.systems.expect::<SwitchTestSystem>();
    test.on_spawn(&ctx);
    test.start(&context.svc_ctx());
    drop(test);
    (context, handle)
  }

  #[test]
  fn it_has_no_view_until_its_started() {
    assert_eq!(SwitchTestSystem::new(SWITCHES).view(), None);
  }

  #[test]
  fn starting_takes_the_program_and_the_back_button_gives_it_back() {
    let (context, handle) = started();
    let ctx = context.svc_ctx().for_system(handle);
    assert!(ctx.slots.holds::<MachineProgram>());

    let mut test = ctx.systems.expect::<SwitchTestSystem>();
    test.on_event(&closed("back"), &ctx);
    assert!(!ctx.slots.holds::<MachineProgram>());
    assert_eq!(test.view(), None);
  }

  #[test]
  fn it_shows_the_switch_that_changed_last() {
    let (context, handle) = started();
    let ctx = context.svc_ctx().for_system(handle);
    let mut test = ctx.systems.expect::<SwitchTestSystem>();
    assert_eq!(test.view().unwrap().last, None);

    test.on_event(&closed("sling"), &ctx);
    test.on_event(&opened("sling"), &ctx);
    test.on_event(&opened("back"), &ctx);
    let view = test.view().unwrap();
    assert_eq!(
      view.last,
      Some(SwitchChange {
        name: "sling",
        closed: false
      })
    );
    assert_eq!(view.changes, 2);
  }
}
