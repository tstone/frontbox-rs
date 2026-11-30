//! The hardware namespaces on [`ServiceContext`] and [`SystemContext`]: `ctx.drivers`, `ctx.switches`, and `ctx.lights`.
//! Each reads the hardware lookup it derefs to, and sends commands to the hardware through [`MachineSystem`].
//!
//! Neither acts as the calling system, so they're the same on both contexts.

use std::ops::Deref;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::app::ROOT_GROUP;
use crate::prelude::app_message::AppMessage;
use crate::prelude::*;

/// `ctx.drivers`: look up drivers (through [`DriverLookup`]), and configure, activate, and deactivate them
#[derive(Clone, Copy)]
pub struct ContextDrivers<'a> {
  machine: MachineAccess<'a>,
}

impl<'a> ContextDrivers<'a> {
  pub(crate) fn new(
    base: &'a AppState,
    groups: &'a Groups,
    app_sender: &'a mpsc::UnboundedSender<AppMessage>,
  ) -> Self {
    Self {
      machine: MachineAccess {
        base,
        groups,
        app_sender,
      },
    }
  }

  /// Configure a driver with a mode (DL). The driver has to be activated again to make it live. See
  /// [`MachineSystem::configure_driver`].
  pub fn configure(&self, driver: impl Into<&'static str>, mode: DriverMode) {
    self
      .machine
      .with(|machine, ctx| machine.configure_driver(driver.into(), mode, ctx));
  }

  /// Activate a driver (TL). See [`MachineSystem::activate_driver`].
  pub fn activate(&self, driver: impl Into<&'static str>, mode: ActivationMode) {
    self
      .machine
      .with(|machine, ctx| machine.activate_driver(driver.into(), mode, ctx));
  }

  /// Deactivate a driver (TL). See [`MachineSystem::deactivate_driver`].
  pub fn deactivate(&self, driver: impl Into<&'static str>, mode: DeactivationMode) {
    self
      .machine
      .with(|machine, ctx| machine.deactivate_driver(driver.into(), mode, ctx));
  }

  /// Whether the driver's current mode is triggered by a physical switch automatically. See
  /// [`MachineSystem::is_switch_triggered`].
  pub fn is_switch_triggered(&self, driver: &str) -> bool {
    self
      .machine
      .with(|machine, ctx| machine.is_switch_triggered(driver, ctx))
      .unwrap_or(false)
  }
}

impl Deref for ContextDrivers<'_> {
  type Target = DriverLookup;

  fn deref(&self) -> &Self::Target {
    &self.machine.base.drivers
  }
}

/// `ctx.switches`: look up switches and their state (through [`SwitchLookup`]), and configure how they report
#[derive(Clone, Copy)]
pub struct ContextSwitches<'a> {
  machine: MachineAccess<'a>,
}

impl<'a> ContextSwitches<'a> {
  pub(crate) fn new(
    base: &'a AppState,
    groups: &'a Groups,
    app_sender: &'a mpsc::UnboundedSender<AppMessage>,
  ) -> Self {
    Self {
      machine: MachineAccess {
        base,
        groups,
        app_sender,
      },
    }
  }

  /// Configure how a switch reports (SL). See [`MachineSystem::configure_switch`].
  pub fn configure(
    &self,
    switch: &str,
    inverted: bool,
    debounce_close: Option<Duration>,
    debounce_open: Option<Duration>,
  ) {
    self.machine.with(|machine, ctx| {
      machine.configure_switch(switch, inverted, debounce_close, debounce_open, ctx)
    });
  }
}

impl Deref for ContextSwitches<'_> {
  type Target = SwitchLookup;

  fn deref(&self) -> &Self::Target {
    &self.machine.base.switches
  }
}

/// `ctx.lights`: look up lights (through [`LightLookup`]), and set LEDs directly
///
/// Setting an LED forces it to a color on the hardware right away. It isn't declared, so it isn't rendered, flattened,
/// or resolved against other declarations: if `LightManager` (in `frontbox-lighting`) is running and an LED is declared, the next render that
/// changes it writes over whatever was set here.
#[derive(Clone, Copy)]
pub struct ContextLights<'a> {
  machine: MachineAccess<'a>,
}

impl<'a> ContextLights<'a> {
  pub(crate) fn new(
    base: &'a AppState,
    groups: &'a Groups,
    app_sender: &'a mpsc::UnboundedSender<AppMessage>,
  ) -> Self {
    Self {
      machine: MachineAccess {
        base,
        groups,
        app_sender,
      },
    }
  }

  /// Set the color of each LED, by index on the port/breakout, in a single command (RD). Each color is corrected by its
  /// LED's [`ColorCorrection`] and put into its channel order.
  pub fn set(&self, address: ExpAddress, led_states: Vec<(u8, Rgb)>) {
    let base = self.machine.base;
    let corrections = base.lights.resolve_corrections(&base.config);
    let led_states = led_states
      .into_iter()
      .map(|(index, color)| {
        (
          index,
          base.lights.wire_color(address, index, color, &corrections),
        )
      })
      .collect();
    self
      .machine
      .with(|machine, _| machine.set_leds(address, led_states));
  }

  /// Set the LEDs at `indexes` on a port/breakout to the same color (RB). LEDs that are sent it differently (another
  /// correction or channel order) are set in a command each.
  pub fn set_multiple(&self, address: ExpAddress, color: Rgb, indexes: Vec<u8>) {
    let base = self.machine.base;
    let corrections = base.lights.resolve_corrections(&base.config);
    let groups = group_by_wire_color(indexes.into_iter().map(|index| {
      (
        index,
        base.lights.wire_color(address, index, color, &corrections),
      )
    }));
    self.machine.with(|machine, _| {
      for (wire, indexes) in groups {
        machine.set_multiple_leds(address, wire, indexes);
      }
    });
  }

  /// Set every LED on a port/breakout to the same color (RA). It's sent as most of its LEDs take it, then LEDs that
  /// take it differently (another correction or channel order) are set again (RB).
  pub fn set_all(&self, address: ExpAddress, color: Rgb) {
    let base = self.machine.base;
    let corrections = base.lights.resolve_corrections(&base.config);
    let wire_color = |index: u8| base.lights.wire_color(address, index, color, &corrections);
    let mut groups = group_by_wire_color(
      base
        .lights
        .indexes_on(address)
        .map(|index| (index, wire_color(index))),
    );
    groups.sort_by_key(|(_, indexes)| std::cmp::Reverse(indexes.len()));
    // with no LEDs defined, as an undefined LED takes it
    let all = groups
      .first()
      .map(|(wire, _)| *wire)
      .unwrap_or_else(|| wire_color(u8::MAX));

    self.machine.with(|machine, _| {
      machine.set_all_leds(address, all);
      for (wire, indexes) in groups.into_iter().skip(1) {
        machine.set_multiple_leds(address, wire, indexes);
      }
    });
  }

  /// Set entries of a board's color table (RT), each to a color as it's sent. Unlike [`set`](Self::set), the colors
  /// aren't corrected or put in a channel order: an entry is shared by every LED on the board that's set to it, and
  /// LEDs with different corrections or channel orders need different entries for the same color. LEDs already set to
  /// an entry change to its new color.
  ///
  /// The machine keeps the entries, and sends them again when it reconnects.
  pub fn set_color_table(&self, address: ExpAddress, entries: Vec<(u8, Rgb)>) {
    self
      .machine
      .with(|machine, _| machine.set_color_table(address, entries));
  }

  /// Set each LED, by index on the port/breakout, to an entry of its board's color table in a single command (RC). See
  /// [`set_color_table`](Self::set_color_table).
  pub fn set_from_table(&self, address: ExpAddress, led_states: Vec<(u8, u8)>) {
    self
      .machine
      .with(|machine, _| machine.set_leds_from_table(address, led_states));
  }

  /// Set the white channel of each LED, by index on the port/breakout, in a single command (RZ)
  pub fn set_white(&self, address: ExpAddress, led_states: Vec<(u8, u8)>) {
    self
      .machine
      .with(|machine, _| machine.set_leds_white(address, led_states));
  }
}

impl Deref for ContextLights<'_> {
  type Target = LightLookup;

  fn deref(&self) -> &Self::Target {
    &self.machine.base.lights
  }
}

/// What a hardware namespace holds to reach [`MachineSystem`]. It can't hold a [`ServiceContext`], which holds it, so
/// it builds one when it needs it.
#[derive(Clone, Copy)]
struct MachineAccess<'a> {
  base: &'a AppState,
  groups: &'a Groups,
  app_sender: &'a mpsc::UnboundedSender<AppMessage>,
}

impl MachineAccess<'_> {
  /// Run `f` on the machine, which the framework runs at the top level. Logs an error and returns `None` if it isn't
  /// running.
  fn with<R>(&self, f: impl FnOnce(&mut MachineSystem, &ServiceContext) -> R) -> Option<R> {
    let ctx = ServiceContext::new(self.base, self.groups, self.app_sender);
    let machine = self
      .groups
      .get(&ROOT_GROUP)
      .and_then(|root| root.get_by_type::<MachineSystem>());
    match machine {
      Some(mut machine) => Some(f(&mut machine, &ctx)),
      None => {
        log::error!(target: "frontbox::machine", "Machine not running.");
        None
      }
    }
  }
}

/// Group LED indexes by the color they're sent, keeping the order each first appears in
fn group_by_wire_color(leds: impl Iterator<Item = (u8, Rgb)>) -> Vec<(Rgb, Vec<u8>)> {
  let mut groups: Vec<(Rgb, Vec<u8>)> = Vec::new();
  for (index, wire) in leds {
    match groups.iter_mut().find(|(w, _)| *w == wire) {
      Some((_, indexes)) => indexes.push(index),
      None => groups.push((wire, vec![index])),
    }
  }
  groups
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_group_by_wire_color() {
    let red = Rgb::new(255, 0, 0);
    let green = Rgb::new(0, 255, 0);
    let leds = [(0, green), (1, red), (2, green)];
    assert_eq!(
      group_by_wire_color(leds.into_iter()),
      vec![(green, vec![0, 2]), (red, vec![1])]
    );
  }
}
