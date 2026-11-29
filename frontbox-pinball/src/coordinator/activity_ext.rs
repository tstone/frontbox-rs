use frontbox_core::prelude::*;

use crate::{Activity, MachineCoordinator};

pub trait ActivityExt {
  /// Registers an activity this system runs with the coordinator, so it can be selected. Call it from `on_spawn`. The
  /// coordinator has to be running by then, so add it to the app before the systems that register with it. See
  /// `MachineCoordinator::register_activity`.
  fn register_activity(&self, activity: Activity);

  /// [`ActivityExt::register_activity`], with a line about it for the menu to show under its name, such as "Everyone on
  /// one team"
  fn register_activity_with_description(&self, activity: Activity, description: &'static str);

  /// Selects the activity named `name`. See `MachineCoordinator::select`.
  fn select_activity(&self, name: &str) -> bool;

  /// Opens the menu a player selects an activity from. Returns whether it opened: it doesn't while an activity is
  /// running. See `MachineCoordinator::open_menu`.
  fn open_activity_menu(&self) -> bool;

  /// Ends the entertainment or utility this system runs, returning the machine to attract mode. See
  /// `MachineCoordinator::end_activity`.
  fn end_activity(&self);
}

impl<'a> ActivityExt for SystemContext<'a> {
  fn register_activity(&self, activity: Activity) {
    register(self, activity, None);
  }

  fn register_activity_with_description(&self, activity: Activity, description: &'static str) {
    register(self, activity, Some(description));
  }

  fn select_activity(&self, name: &str) -> bool {
    let ctx = self;
    self
      .systems
      .with::<MachineCoordinator, _>(|coordinator| coordinator.select(name, ctx.into()))
      .unwrap_or(false)
  }

  fn open_activity_menu(&self) -> bool {
    let ctx = self;
    self
      .systems
      .with::<MachineCoordinator, _>(|coordinator| coordinator.open_menu(ctx.into()))
      .unwrap_or(false)
  }

  fn end_activity(&self) {
    let ctx = self;
    self
      .systems
      .with::<MachineCoordinator, _>(|coordinator| coordinator.end_activity(ctx.id(), ctx.into()));
  }
}

fn register(ctx: &SystemContext, activity: Activity, description: Option<&'static str>) {
  let Some(mut coordinator) = ctx.systems.get::<MachineCoordinator>() else {
    log::error!(
      target: "frontbox::coordinator",
      "{} can't be registered, as no MachineCoordinator is running. Add it to the app before the systems that \
       register activities.",
      activity.name()
    );
    return;
  };
  coordinator.register_activity(ctx.id(), activity, description, ctx.into());
}
