use frontbox_core::prelude::*;

use crate::coin_door::{CoinDoor, MenuButton, MenuButtonPressed, MenuButtonReleased};
use crate::operator_menu::SwitchTest;
use crate::operator_menu::operator_menu_system::{BACK_SOUND, play_sound};

/// Played as each switch closes, so switches can be tested without watching the display
const SWITCH_CLOSED_SOUND: &str = frontbox_display::bundled_sounds::MENU_TICK;

/// A switch test: while it runs, it reports each switch that closes or opens, so an operator can press switches by
/// hand and see that each one is wired and working. It's a tool started from the operator menu, which it takes the
/// [`MachineProgram`] slot over from. Each switch closing plays a tick, so switches can be tested without watching the
/// display. The menu's back button ends it ([`MenuButtonPressed`]), and gives the slot back.
///
/// It reports nothing until the select button that started it is let go ([`MenuButtonReleased`]), so that release
/// isn't the first thing it shows.
///
/// Closing the coin door ends it too.
///
/// It draws nothing: it publishes what to show as the [`SwitchTest`] state, and
/// [`SwitchTestScreenSystem`](crate::operator_menu::SwitchTestScreenSystem) shows it.
///
/// ```rust,ignore
/// app.system(SwitchTestSystem::new());
/// app.system(SwitchTestScreenSystem::new());
///
/// MenuSection::new("Tests").action("Switch Test", |ctx| {
///   ctx.systems.with::<SwitchTestSystem, _>(|test| test.start(ctx.into()));
/// })
/// ```
pub struct SwitchTestSystem {
  handle: SystemHandle,
  /// The select button is still down from the press that started the test. Nothing is reported until it's let go.
  select_held_from_start: bool,
  /// It holds the slot
  running: bool,
  /// The switch that changed last, since the test started
  last: Option<SwitchChange>,
  /// How many changes there have been since the test started
  changes: u32,
}

impl SwitchTestSystem {
  pub fn new() -> Self {
    Self {
      handle: SystemHandle::default(),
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
    self.select_held_from_start = true;
    self.publish(ctx);
  }

  /// What the test shows, or `None` while it isn't running
  fn view(&self) -> Option<SwitchTestView> {
    self.running.then_some(SwitchTestView {
      last: self.last,
      changes: self.changes,
    })
  }

  /// Sets [`SwitchTest`] to what the test shows now. Called after anything that can change it.
  fn publish(&self, ctx: &SystemContext) {
    ctx.states.set(SwitchTest(self.view()));
  }

  fn end(&mut self, ctx: &SystemContext) {
    log::info!(target: "frontbox::switches", "Switch test ended");
    self.running = false;
    ctx.slots.release::<MachineProgram>();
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

impl Default for SwitchTestSystem {
  fn default() -> Self {
    Self::new()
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
  fn on_deactivate(&mut self, ctx: &SystemContext) {
    self.running = false;
    self.publish(ctx);
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.running = true;
    self.publish(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(pressed) = event.downcast_ref::<MenuButtonPressed>() {
      if pressed.button == MenuButton::Back {
        play_sound(BACK_SOUND, ctx);
        self.end(ctx);
      }
    } else if let Some(door) = event.downcast_ref::<StateChanged<CoinDoor>>() {
      if door.to == CoinDoor::Closed {
        self.end(ctx);
      }
    } else if let Some(released) = event.downcast_ref::<MenuButtonReleased>() {
      if released.button == MenuButton::Select {
        self.select_held_from_start = false;
      }
    } else if self.select_held_from_start {
      // the menu took that press, and its release comes as a switch before it comes as a button
    } else if let Some(event) = event.downcast_ref::<SwitchClosed>() {
      play_sound(SWITCH_CLOSED_SOUND, ctx);
      self.changed(&event.switch, true);
    } else if let Some(event) = event.downcast_ref::<SwitchOpened>() {
      self.changed(&event.switch, false);
    }
    self.publish(ctx);
  }
}

/// What a running switch test shows, in the [`SwitchTest`] state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SwitchTestView {
  /// The switch that changed last. `None` until one does.
  pub last: Option<SwitchChange>,
  /// How many changes there have been since the test started
  pub changes: u32,
}

/// A switch closing or opening
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SwitchChange {
  /// The switch's name
  pub name: &'static str,
  /// Whether it closed. It opened otherwise.
  pub closed: bool,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn pressed(button: MenuButton) -> MenuButtonPressed {
    MenuButtonPressed {
      button,
      repeated: false,
    }
  }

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
    let handle = context.insert_system(SwitchTestSystem::new());
    let ctx = context.svc_ctx().for_system(handle);
    let mut test = ctx.systems.expect::<SwitchTestSystem>();
    test.on_spawn(&ctx);
    test.start(&context.svc_ctx());
    // the press that started it
    test.on_event(&opened("select"), &ctx);
    test.on_event(
      &MenuButtonReleased {
        button: MenuButton::Select,
      },
      &ctx,
    );
    drop(test);
    (context, handle)
  }

  #[test]
  fn it_has_no_view_until_its_started() {
    assert_eq!(SwitchTestSystem::new().view(), None);
  }

  #[test]
  fn starting_takes_the_program_and_the_back_button_gives_it_back() {
    let (context, handle) = started();
    let ctx = context.svc_ctx().for_system(handle);
    assert!(ctx.slots.holds::<MachineProgram>());

    let mut test = ctx.systems.expect::<SwitchTestSystem>();
    test.on_event(&pressed(MenuButton::Back), &ctx);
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
    test.on_event(&pressed(MenuButton::Inc), &ctx);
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
