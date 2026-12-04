use frontbox_core::prelude::*;

use frontbox_display::menu::{
  CoinDoorClosed, CoinDoorOpened, MenuButton, MenuButtonPressed, MenuButtonReleased,
};

use crate::coin_door::CoinDoor;

/// Reads the coin door switch into the `CoinDoor` state, for systems that act differently while an operator has the
/// door open. Ball search doesn't run, and with `configs::IGNORE_DRAINS_WITH_COIN_DOOR_OPEN` a drain is put back into
/// play rather than counting (no ball save, no end of turn), so an operator can lift the glass and take out a stuck
/// ball.
///
///
/// It's also the one system that knows the door's switches by name. It sends `CoinDoorOpened` and `CoinDoorClosed`,
/// and with [`menu_buttons`](Self::menu_buttons), `MenuButtonPressed` and `MenuButtonReleased` for the four menu
/// buttons. The operator menu and its tools listen for those rather than reading switches.
///
/// ## Setup
/// ```rust,ignore
/// // at the root
/// CoinDoorSystem::new(coin_door::OPEN_SWITCH.name).menu_buttons(BACK, SELECT, INC, DEC)
/// ```
pub struct CoinDoorSystem {
  /// Closed while the door is shut
  switch: &'static str,
  /// The switch of each menu button
  menu_buttons: Vec<(&'static str, MenuButton)>,
}

impl CoinDoorSystem {
  pub fn new(switch: &'static str) -> Self {
    Self {
      switch,
      menu_buttons: Vec::new(),
    }
  }

  /// The switches of the four menu buttons on the door
  pub fn menu_buttons(
    mut self,
    back: &'static str,
    select: &'static str,
    inc: &'static str,
    dec: &'static str,
  ) -> Self {
    self.menu_buttons = vec![
      (back, MenuButton::Back),
      (select, MenuButton::Select),
      (inc, MenuButton::Inc),
      (dec, MenuButton::Dec),
    ];
    self
  }

  fn menu_button(&self, switch: &Switch) -> Option<MenuButton> {
    self
      .menu_buttons
      .iter()
      .find(|(name, _)| *name == switch.name)
      .map(|(_, button)| *button)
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
      ctx.emit(CoinDoorOpened);
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(SwitchOpened { switch }) = event.downcast_ref::<SwitchOpened>() {
      if switch.name == self.switch {
        log::info!(target: "frontbox::coin_door", "Coin door opened");
        ctx.states.set(CoinDoor::Open);
        ctx.emit(CoinDoorOpened);
      } else if let Some(button) = self.menu_button(switch) {
        ctx.emit(MenuButtonReleased { button });
      }
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      if switch.name == self.switch {
        log::info!(target: "frontbox::coin_door", "Coin door closed");
        ctx.states.set(CoinDoor::Closed);
        ctx.emit(CoinDoorClosed);
      } else if let Some(button) = self.menu_button(switch) {
        ctx.emit(MenuButtonPressed { button });
      }
    }
  }
}
