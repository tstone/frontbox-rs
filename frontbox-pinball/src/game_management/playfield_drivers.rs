use frontbox_core::prelude::*;

use crate::TurnPhase;

/// Makes the playfield live for each turn. Drivers matching `drivers` that fire from a switch (slings, pops, flippers,
/// etc.) are live while a turn is being played (`TurnPhase::Starting` or `Active`), and disabled when it ends
/// (including on a tilt), when the game ends, and while it's paused. Drivers fired by the game instead (virtual switch
/// triggers like ejects and resets) are left alone even when they match.
///
/// It reads only `TurnPhase`, so it works with any `GameManager`. Add it at the root.
///
/// ```rust,ignore
/// app.system(PlayfieldDrivers::new(DriverQ::tag::<Playfield>()))
/// ```
pub struct PlayfieldDrivers {
  drivers: DriverQ,
}

impl PlayfieldDrivers {
  pub fn new(drivers: DriverQ) -> Self {
    Self { drivers }
  }

  fn switch_triggered(&self, ctx: &SystemContext) -> Vec<&'static str> {
    self
      .drivers
      .query_names(ctx.into())
      .into_iter()
      .filter(|driver| ctx.drivers.is_switch_triggered(driver))
      .collect()
  }

  fn activate(&self, ctx: &SystemContext) {
    log::info!(target: "frontbox::playfield_drivers", "Activating playfield drivers for the turn");
    for driver in self.switch_triggered(ctx) {
      ctx.drivers.activate(driver, ActivationMode::Automatic);
    }
  }

  fn deactivate(&self, ctx: &SystemContext) {
    log::info!(target: "frontbox::playfield_drivers", "Deactivating playfield drivers");
    for driver in self.switch_triggered(ctx) {
      ctx.drivers.deactivate(driver, DeactivationMode::Disabled);
    }
  }
}

impl System for PlayfieldDrivers {
  fn description() -> Option<&'static str> {
    Some("Turns the flippers, slingshots, and pop bumpers on for each turn, and off when it ends")
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.is_any(&[TurnPhase::Starting, TurnPhase::Active])
  }

  fn on_deactivate(&mut self, ctx: &SystemContext) {
    self.deactivate(ctx);
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.activate(ctx);
  }
}
