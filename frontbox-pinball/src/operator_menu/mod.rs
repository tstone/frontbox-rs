mod dmd_operator_menu_screen_system;
mod operator_menu_system;
mod switch_test_screen_system;
mod switch_test_system;

pub use dmd_operator_menu_screen_system::*;
pub use operator_menu_system::*;
pub use switch_test_screen_system::*;
pub use switch_test_system::*;

use frontbox_core::prelude::*;

/// What the operator menu shows, set by [`OperatorMenuSystem`]. `None` while the door is closed, or while a tool the
/// menu started runs. Read it with `ctx.states.get::<OperatorMenu>()`, or watch `StateChanged<OperatorMenu>`. It's the
/// same whatever the machine shows it on: a system for the machine's display reads it and draws it.
#[derive(State, Serialize, Default, Clone, Copy, PartialEq)]
pub struct OperatorMenu(pub Option<OperatorMenuView>);

/// What the switch test shows, set by [`SwitchTestSystem`]. `None` while it isn't running. Read it with
/// `ctx.states.get::<SwitchTest>()`, or watch `StateChanged<SwitchTest>`.
#[derive(State, Serialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SwitchTest(pub Option<SwitchTestView>);
