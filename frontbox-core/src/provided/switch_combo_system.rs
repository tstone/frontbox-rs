use crate::prelude::*;
use crate::provided::SwitchCombo;

/// Runs a closure when every switch matched by a query is closed at the same time. See `SwitchCombo` for `within` and
/// `held_for`, and to notice a combo from inside another system.
///
/// ```ignore
/// SwitchComboSystem::new(SwitchQ::names(["l_flipper", "start"]))
///   .held_for(Duration::from_millis(1250))
///   .on_combo(|ctx| ctx.emit(Example));
/// ```
pub struct SwitchComboSystem {
  combo: SwitchCombo,
  on_combo: Box<dyn FnMut(&SystemContext) + Send + Sync>,
}

impl SwitchComboSystem {
  pub fn new(switches: impl Into<SwitchQ>) -> Self {
    Self {
      combo: SwitchCombo::new(switches),
      on_combo: Box::new(|_| {}),
    }
  }

  /// Every switch must close within `window` of the first one
  pub fn within(mut self, window: Duration) -> Self {
    self.combo = self.combo.within(window);
    self
  }

  /// Every switch must stay closed for `duration` before the combo fires
  pub fn held_for(mut self, duration: Duration) -> Self {
    self.combo = self.combo.held_for(duration);
    self
  }

  /// Runs when the combo completes
  pub fn on_combo(mut self, on_combo: impl FnMut(&SystemContext) + Send + Sync + 'static) -> Self {
    self.on_combo = Box::new(on_combo);
    self
  }
}

impl System for SwitchComboSystem {
  fn description() -> Option<&'static str> {
    Some(
      "Watches for a set of switches pressed together, such as both flipper buttons, and acts when they are",
    )
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if self.combo.on_event(event, ctx) {
      (self.on_combo)(ctx);
    }
  }
}
