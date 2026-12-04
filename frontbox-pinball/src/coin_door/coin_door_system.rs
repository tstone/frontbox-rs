use frontbox_core::prelude::*;
use frontbox_core::provided::VoltageDropping;

use crate::coin_door::{
  CoinDoor, MenuButton, MenuButtonPressed, MenuButtonReleased, MenuButtonSwitches,
};

/// How long inc or dec is held before its press repeats
const REPEAT_DELAY: Duration = Duration::from_millis(500);
/// Time between repeats
const REPEAT_INTERVAL: Duration = Duration::from_millis(150);
/// Time between repeats once [`REPEATS_BEFORE_FAST`] have been sent
const FAST_REPEAT_INTERVAL: Duration = Duration::from_millis(50);
const REPEATS_BEFORE_FAST: u32 = 10;

/// Reads the coin door switch into the `CoinDoor` state, for systems that act differently while an operator has the
/// door open. Ball search doesn't run, and with `configs::IGNORE_DRAINS_WITH_COIN_DOOR_OPEN` a drain is put back into
/// play rather than counting (no ball save, no end of turn), so an operator can lift the glass and take out a stuck
/// ball.
///
///
/// It's also the one system that knows the door's switches by name. With [`menu_buttons`](Self::menu_buttons), it sends
/// `MenuButtonPressed` and `MenuButtonReleased` for the four menu buttons. The operator menu and its tools listen for
/// those rather than reading switches. While inc or dec is held on its own, its press is sent again and again
/// (`MenuButtonPressed::repeated`): after half a second, then faster the longer it's held.
///
/// On a machine whose coin door has an interlock that cuts the high voltage while it's open, list it in the
/// `VoltageDropping` routine. It halts the routine while the door is open and only high voltage outputs have lost
/// their voltage, so the power filter board doesn't report their fuses as blown.
///
/// ## Setup
/// ```rust,ignore
/// // at the root
/// CoinDoorSystem::new(coin_door::OPEN_SWITCH.name).menu_buttons(MenuButtonSwitches {
///   back: BACK,
///   select: SELECT,
///   inc: INC,
///   dec: DEC,
/// })
///
/// // with an interlock on the door
/// app.routine::<VoltageDropping>(routine![CoinDoorSystem]);
/// ```
pub struct CoinDoorSystem {
  /// Closed while the door is shut
  switch: &'static str,
  /// The switch of each menu button
  menu_buttons: Vec<(&'static str, MenuButton)>,
  /// The inc or dec button being held, whose press repeats
  repeating: Option<Repeat>,
}

impl CoinDoorSystem {
  pub fn new(switch: &'static str) -> Self {
    Self {
      switch,
      menu_buttons: Vec::new(),
      repeating: None,
    }
  }

  /// The switches of the four menu buttons on the door
  pub fn menu_buttons(mut self, switches: MenuButtonSwitches) -> Self {
    self.menu_buttons = vec![
      (switches.back, MenuButton::Back),
      (switches.select, MenuButton::Select),
      (switches.inc, MenuButton::Inc),
      (switches.dec, MenuButton::Dec),
    ];
    self
  }

  /// Whether it was given the menu buttons, so it sends their presses
  pub fn has_menu_buttons(&self) -> bool {
    !self.menu_buttons.is_empty()
  }

  fn menu_button(&self, switch: &Switch) -> Option<MenuButton> {
    self
      .menu_buttons
      .iter()
      .find(|(name, _)| *name == switch.name)
      .map(|(_, button)| *button)
  }

  fn pressed(&mut self, button: MenuButton, ctx: &SystemContext) {
    if matches!(button, MenuButton::Inc | MenuButton::Dec) {
      // inc and dec held together don't repeat
      self.repeating = match self.repeating {
        Some(_) => None,
        None => Some(Repeat {
          button,
          next_in: REPEAT_DELAY,
          sent: 0,
        }),
      };
    }
    ctx.emit(MenuButtonPressed {
      button,
      repeated: false,
    });
  }

  fn released(&mut self, button: MenuButton, ctx: &SystemContext) {
    if self.repeating.is_some_and(|repeat| repeat.button == button) {
      self.repeating = None;
    }
    ctx.emit(MenuButtonReleased { button });
  }
}

impl System for CoinDoorSystem {
  fn description() -> Option<&'static str> {
    Some(
      "Notes when the coin door is open, so the game stays out of the way of an operator working on the machine",
    )
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    if ctx.switches.is_open(self.switch).unwrap_or(false) {
      ctx.states.set(CoinDoor::Open);
    }
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    let Some(repeat) = &mut self.repeating else {
      return;
    };
    repeat.next_in = repeat.next_in.saturating_sub(delta);
    if !repeat.next_in.is_zero() {
      return;
    }
    repeat.sent += 1;
    repeat.next_in = match repeat.sent < REPEATS_BEFORE_FAST {
      true => REPEAT_INTERVAL,
      false => FAST_REPEAT_INTERVAL,
    };
    ctx.emit(MenuButtonPressed {
      button: repeat.button,
      repeated: true,
    });
  }

  fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
    if let Some(dropping) = routine.downcast_ref::<VoltageDropping>() {
      // the interlock cut it
      let cut = ctx.states.is(CoinDoor::Open)
        && dropping
          .outputs
          .iter()
          .all(|output| output.is_high_voltage());
      match cut {
        true => ctx.routines.halt::<VoltageDropping>(),
        false => ctx.routines.complete_step::<VoltageDropping>(),
      }
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(SwitchOpened { switch }) = event.downcast_ref::<SwitchOpened>() {
      if switch.name == self.switch {
        log::info!(target: "frontbox::coin_door", "Coin door opened");
        ctx.states.set(CoinDoor::Open);
      } else if let Some(button) = self.menu_button(switch) {
        self.released(button, ctx);
      }
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      if switch.name == self.switch {
        log::info!(target: "frontbox::coin_door", "Coin door closed");
        ctx.states.set(CoinDoor::Closed);
      } else if let Some(button) = self.menu_button(switch) {
        self.pressed(button, ctx);
      }
    }
  }
}

/// Inc or dec held, and when its press is next sent again
#[derive(Debug, Clone, Copy)]
struct Repeat {
  button: MenuButton,
  next_in: Duration,
  /// Repeats sent so far
  sent: u32,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn system() -> CoinDoorSystem {
    CoinDoorSystem::new("door").menu_buttons(MenuButtonSwitches {
      back: "back",
      select: "select",
      inc: "inc",
      dec: "dec",
    })
  }

  fn switch(name: &'static str) -> Switch {
    Switch {
      name,
      ..Default::default()
    }
  }

  /// The presses sent since the last call, as (button, repeated)
  fn presses(context: &mut TestContext) -> Vec<(MenuButton, bool)> {
    context
      .events_emitted()
      .iter()
      .filter_map(|event| event.event.downcast_ref::<MenuButtonPressed>())
      .map(|pressed| (pressed.button, pressed.repeated))
      .collect()
  }

  fn tick(door: &mut CoinDoorSystem, context: &TestContext, ms: u64) {
    door.on_tick(Duration::from_millis(ms), &context.sys_ctx());
  }

  #[test]
  fn a_held_inc_repeats_until_its_let_go() {
    let mut context = TestContext::default();
    let mut door = system();
    door.on_event(&SwitchClosed::new(switch("inc")), &context.sys_ctx());
    assert_eq!(presses(&mut context), [(MenuButton::Inc, false)]);

    tick(&mut door, &context, 499);
    assert_eq!(presses(&mut context), []);
    tick(&mut door, &context, 1);
    tick(&mut door, &context, 150);
    assert_eq!(
      presses(&mut context),
      [(MenuButton::Inc, true), (MenuButton::Inc, true)]
    );

    door.on_event(&SwitchOpened::new(switch("inc")), &context.sys_ctx());
    tick(&mut door, &context, 1000);
    assert_eq!(presses(&mut context), []);
  }

  #[test]
  fn repeats_come_faster_the_longer_its_held() {
    let mut context = TestContext::default();
    let mut door = system();
    door.on_event(&SwitchClosed::new(switch("dec")), &context.sys_ctx());
    tick(&mut door, &context, 500);
    for _ in 1..REPEATS_BEFORE_FAST {
      tick(&mut door, &context, 150);
    }
    presses(&mut context);
    tick(&mut door, &context, 50);
    assert_eq!(presses(&mut context), [(MenuButton::Dec, true)]);
  }

  #[test]
  fn inc_and_dec_held_together_dont_repeat() {
    let mut context = TestContext::default();
    let mut door = system();
    door.on_event(&SwitchClosed::new(switch("inc")), &context.sys_ctx());
    door.on_event(&SwitchClosed::new(switch("dec")), &context.sys_ctx());
    presses(&mut context);
    tick(&mut door, &context, 1000);
    assert_eq!(presses(&mut context), []);
  }

  static DOOR_SWITCH: std::sync::LazyLock<SwitchDefinition> =
    std::sync::LazyLock::new(|| SwitchDefinition::new("door").build());

  #[test]
  fn the_high_voltage_cut_while_the_door_is_open_isnt_a_blown_fuse() {
    use frontbox_core::provided::FuseBlown;
    use frontbox_core::testing::Scenario;

    let mut app = App::new(BootConfig {
      config_path: None,
      io_network: IoNetwork::new(vec![
        IoBoard::custom(8, 8, DriverVoltage::High).wire_switch(0, &DOOR_SWITCH),
      ]),
      exp_network: ExpNetwork::new(vec![ExpBoard::neuron("FP-CPU-2000-6").wire_power_filter(1)]),
      ..Default::default()
    });
    app
      .system(CoinDoorSystem::new("door"))
      .routine::<VoltageDropping>(routine![CoinDoorSystem]);
    let mut s = Scenario::new(app).closed(["door"]).start();
    let blown = s.record(|e: &FuseBlown| e.output);

    s.open_switch("door");
    s.blow_fuse(PowerOutput::HighVoltage1);
    s.blow_fuse(PowerOutput::HighVoltage2);
    s.advance(Duration::from_secs(60));
    assert!(blown.take().is_empty());

    // a fuse that isn't on the high voltage is reported, door open or not
    s.blow_fuse(PowerOutput::Cabinet);
    s.advance(Duration::from_secs(13));
    assert!(!blown.take().is_empty());

    // with the door closed, the high voltage without voltage is a blown fuse
    s.replace_fuse(PowerOutput::Cabinet);
    s.close_switch("door");
    s.advance(Duration::from_secs(13));
    assert_eq!(
      blown.take(),
      [PowerOutput::HighVoltage1, PowerOutput::HighVoltage2]
    );
  }

  #[test]
  fn select_and_back_dont_repeat() {
    let mut context = TestContext::default();
    let mut door = system();
    door.on_event(&SwitchClosed::new(switch("select")), &context.sys_ctx());
    presses(&mut context);
    tick(&mut door, &context, 1000);
    assert_eq!(presses(&mut context), []);
  }
}
