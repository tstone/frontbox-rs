use std::collections::HashMap;

use crate::app::app_tracer::TraceEvent;
use crate::prelude::*;
use crate::provided::{MissingDependencies, MissingDependency};
use crate::systems::CheckedSystem;

/// Checks that the systems each system needs ([`System::requires`]) are running where it can find them, once spawning
/// has settled: a tick after the last system spawned or despawned, so the children systems spawn as they start are
/// there too. It logs each one that's missing as an error, publishes them all as [`MissingDependencies`], and sends
/// the console what was found for each.
///
/// The framework starts it.
pub struct DependencyCheckSystem {
  /// A system spawned or despawned since the last check
  changed: bool,
  /// A tick has passed since the last change
  waited: bool,
  /// What was last found for each system that needs others, by its id
  checked: HashMap<u64, Vec<CheckedDependency>>,
}

impl DependencyCheckSystem {
  pub fn new() -> Self {
    Self {
      changed: false,
      waited: false,
      checked: HashMap::new(),
    }
  }

  fn check(&mut self, ctx: &SystemContext) {
    let systems = ctx.check_dependencies();
    for system in &systems {
      let before = self.checked.get(&system.id);
      if before == Some(&system.dependencies) {
        continue;
      }
      report(system, before.map(Vec::as_slice), ctx);
      self.checked.insert(system.id, system.dependencies.clone());
    }
    self
      .checked
      .retain(|id, _| systems.iter().any(|system| system.id == *id));

    ctx.states.set(MissingDependencies(
      systems
        .iter()
        .flat_map(|system| {
          system
            .dependencies
            .iter()
            .filter(|dependency| dependency.found.is_none())
            .map(|dependency| MissingDependency {
              system: system.name,
              system_id: system.id,
              dependency: dependency.name,
            })
        })
        .collect(),
    ));
  }
}

impl Default for DependencyCheckSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for DependencyCheckSystem {
  fn description() -> Option<&'static str> {
    Some("Checks that the systems each system needs are running")
  }

  fn on_spawn(&mut self, _ctx: &SystemContext) {
    self.changed = true;
  }

  fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
    if event.is::<SystemSpawned>() || event.is::<SystemDespawned>() {
      self.changed = true;
      self.waited = false;
    }
  }

  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    if !self.changed {
      return;
    }
    if !self.waited {
      self.waited = true;
      return;
    }
    self.changed = false;
    self.waited = false;
    self.check(ctx);
  }
}

/// Logs what changed for `system` since `before`, and sends the console what was found
fn report(system: &CheckedSystem, before: Option<&[CheckedDependency]>, ctx: &SystemContext) {
  let was_missing = |name: &str| {
    before.is_some_and(|before| {
      before
        .iter()
        .any(|dependency| dependency.name == name && dependency.found.is_none())
    })
  };
  for dependency in &system.dependencies {
    match dependency.found {
      None if !was_missing(dependency.name) => log::error!(
        target: "frontbox::systems",
        "{} needs {}, which isn't running where it can find it. Add it to the app, or as a public child of a system \
         it can find.",
        system.name,
        dependency.name
      ),
      Some(_) if was_missing(dependency.name) => log::info!(
        target: "frontbox::systems",
        "{} found {}, which it needs",
        system.name,
        dependency.name
      ),
      _ => {}
    }
  }
  ctx.trace(TraceEvent::SystemDependenciesChecked {
    id: system.id,
    dependencies: system.dependencies.clone(),
  });
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::Scenario;

  struct Needed;
  impl System for Needed {}

  struct Needs;
  impl System for Needs {
    fn requires(requires: &mut Requires<Self>) {
      requires.system::<Needed>();
    }
  }

  trait Service {}
  struct Provider;
  impl Service for Provider {}
  impl System for Provider {
    fn provides(provides: &mut Provides<Self>) {
      provides.add::<dyn Service>(|s| s);
    }
  }

  struct NeedsService;
  impl System for NeedsService {
    fn requires(requires: &mut Requires<Self>) {
      requires.provider::<dyn Service>();
    }
  }

  /// Spawns `Needs`, and then `Needed`, as its own children
  struct Parent;
  impl System for Parent {
    fn on_spawn(&mut self, ctx: &SystemContext) {
      ctx.systems.spawn(Needs);
      ctx.systems.spawn(Needed);
    }
  }
  fn missing(systems: Vec<SystemContainer>) -> Vec<&'static str> {
    let mut app = App::new(BootConfig {
      config_path: None,
      ..Default::default()
    });
    for system in systems {
      app.system(system);
    }
    let mut s = Scenario::new(app).start();
    s.advance(Duration::from_millis(100));
    s.act(|ctx| ctx.states.get::<MissingDependencies>())
      .0
      .into_iter()
      .map(|missing| missing.dependency)
      .collect()
  }

  #[test]
  fn a_dependency_that_isnt_running_is_missing() {
    assert_eq!(
      missing(vec![Needs.into()]),
      [std::any::type_name::<Needed>()]
    );
  }

  #[test]
  fn a_dependency_added_after_the_system_is_found() {
    assert!(missing(vec![Needs.into(), Needed.into()]).is_empty());
  }

  #[test]
  fn a_trait_a_system_provides_is_found() {
    assert_eq!(missing(vec![NeedsService.into()]).len(), 1);
    assert!(missing(vec![NeedsService.into(), Provider.into()]).is_empty());
  }

  #[test]
  fn a_sibling_spawned_after_it_is_found() {
    assert!(missing(vec![Parent.into()]).is_empty());
  }

  #[test]
  fn another_systems_private_child_is_missing() {
    // `Needed` is only found by `Parent`'s children
    struct ParentOfNeeded;
    impl System for ParentOfNeeded {
      fn on_spawn(&mut self, ctx: &SystemContext) {
        ctx.systems.spawn(Needed);
      }
    }
    assert_eq!(missing(vec![ParentOfNeeded.into(), Needs.into()]).len(), 1);
  }
}
