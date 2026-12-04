mod dmd_menu_system;
mod operator_menu_system;
mod switch_test_screen_system;
mod switch_test_system;

pub use dmd_menu_system::*;
pub use operator_menu_system::*;
pub use switch_test_screen_system::*;
pub use switch_test_system::*;

use frontbox_core::prelude::*;

/// The coin door opened. Sent by the system that reads the door's switch (`CoinDoorSystem` in `frontbox-pinball`),
/// and when that system spawns with the door already open.
#[derive(Debug, Clone, Serialize, Event)]
pub struct CoinDoorOpened;

/// The coin door closed
#[derive(Debug, Clone, Serialize, Event)]
pub struct CoinDoorClosed;

/// One of the menu buttons on the coin door was pressed. The operator menu and the tools it starts listen for this
/// rather than for the buttons' switches, which only the system that sends it knows by name.
#[derive(Debug, Clone, Serialize, Event)]
pub struct MenuButtonPressed {
  pub button: MenuButton,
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
