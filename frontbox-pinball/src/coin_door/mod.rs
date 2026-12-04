mod coin_door_system;

pub use coin_door_system::*;

use frontbox_core::prelude::*;

/// Whether the coin door is open, set by `CoinDoorSystem`. Read it with `ctx.states.is(CoinDoor::Open)`, or watch
/// `StateChanged<CoinDoor>`. Closed without a `CoinDoorSystem`.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CoinDoor {
  #[default]
  Closed,
  Open,
}

/// One of the menu buttons on the coin door was pressed, sent by `CoinDoorSystem`. The operator menu and the tools it
/// starts listen for this rather than for the buttons' switches, which only `CoinDoorSystem` knows by name.
///
/// While inc or dec is held on its own, it's sent again and again, faster the longer it's held, with `repeated` set.
#[derive(Debug, Clone, Serialize, Event)]
pub struct MenuButtonPressed {
  pub button: MenuButton,
  /// Sent again because the button is still held, rather than for it going down
  pub repeated: bool,
}

/// A menu button was let go
#[derive(Debug, Clone, Serialize, Event)]
pub struct MenuButtonReleased {
  pub button: MenuButton,
}

/// The four menu buttons on the coin door
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum MenuButton {
  Back,
  Select,
  /// Moves down a list, or raises a value
  Inc,
  /// Moves up a list, or lowers a value
  Dec,
}

/// The switch of each menu button on the coin door, by name, for [`CoinDoorSystem::menu_buttons`]
#[derive(Debug, Clone, Copy)]
pub struct MenuButtonSwitches {
  pub back: &'static str,
  pub select: &'static str,
  pub inc: &'static str,
  pub dec: &'static str,
}
