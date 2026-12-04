mod dmd_menu_system;
mod operator_menu_system;
mod switch_test_screen_system;
mod switch_test_system;

pub use dmd_menu_system::*;
pub use operator_menu_system::*;
pub use switch_test_screen_system::*;
pub use switch_test_system::*;

/// A context whose coin door switch, `door`, is open
#[cfg(test)]
pub(crate) fn door_open_context() -> frontbox_core::prelude::TestContext {
  use frontbox_core::prelude::*;
  let mut context = TestContext::default();
  context.insert_switch(Switch {
    name: "door",
    id: 0,
    ..Default::default()
  });
  context.update_switch_states(vec![SwitchState::Open]);
  context
}
