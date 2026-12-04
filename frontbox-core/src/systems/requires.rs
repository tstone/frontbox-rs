//! The systems a system needs to work, listed in [`System::requires`]. Once spawning settles, `DependencyCheckSystem`
//! looks for each one from where the system is, as a lookup from it would, and reports any that's missing.

use std::any::{TypeId, type_name};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::app::Groups;
use crate::app::GroupsExt;
use crate::prelude::*;

/// The systems a system of type `T` needs. Filled in by [`System::requires`].
pub struct Requires<T> {
  dependencies: Vec<Dependency>,
  _system: PhantomData<fn(T)>,
}

impl<T: System> Requires<T> {
  /// The systems `T` needs
  pub(crate) fn collect() -> Dependencies {
    let mut requires = Self {
      dependencies: Vec::new(),
      _system: PhantomData,
    };
    T::requires(&mut requires);
    Dependencies(requires.dependencies.into())
  }

  /// Needs a system of type `S`, found as `ctx.systems.get::<S>()` finds it
  pub fn system<S: System + 'static>(&mut self) -> &mut Self {
    self.dependencies.push(Dependency {
      type_id: TypeId::of::<S>(),
      name: type_name::<S>(),
    });
    self
  }

  /// Needs a system providing the trait `I`, found as `ctx.systems.get_dyn::<I>()` finds it (see
  /// [`System::provides`])
  pub fn provider<I: ?Sized + 'static>(&mut self) -> &mut Self {
    self.dependencies.push(Dependency {
      type_id: TypeId::of::<I>(),
      name: type_name::<I>(),
    });
    self
  }
}

/// The systems a system needs, with their types erased so every container can hold them
#[derive(Clone, Default)]
pub(crate) struct Dependencies(Arc<[Dependency]>);

impl Dependencies {
  pub(crate) fn iter(&self) -> impl Iterator<Item = &Dependency> {
    self.0.iter()
  }

  pub(crate) fn is_empty(&self) -> bool {
    self.0.is_empty()
  }
}

/// A system type, or a trait a system provides, that another system needs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dependency {
  /// Of the system's type, or of the trait object (`TypeId::of::<dyn BallManager>()`)
  pub(crate) type_id: TypeId,
  /// Its type's name, such as `frontbox_pinball::coin_door::CoinDoorSystem`
  pub(crate) name: &'static str,
}

/// A dependency of a system, and the system found for it from where that system is
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CheckedDependency {
  /// Its type's name, or the trait's (`dyn frontbox_pinball::BallManager`)
  pub name: &'static str,
  /// The id of the system found for it. `None` if it's missing.
  pub found: Option<u64>,
}

/// A system that needs others, and what was found for each
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedSystem {
  pub(crate) id: u64,
  pub(crate) name: &'static str,
  pub(crate) dependencies: Vec<CheckedDependency>,
}

/// Looks for each system's dependencies from where it is, as its lookups would. Leaves out systems that need none.
pub(crate) fn check_dependencies(groups: &Groups) -> Vec<CheckedSystem> {
  let mut checked = Vec::new();
  for (key, group) in groups.iter() {
    for id in group.ids() {
      let Some(dependencies) = group.dependencies_of(id) else {
        continue;
      };
      let handle = SystemHandle::new(*id, *key);
      checked.push(CheckedSystem {
        id: *id,
        name: group.name_of(id).unwrap_or("<unnamed>"),
        dependencies: dependencies
          .iter()
          .map(|dependency| CheckedDependency {
            name: dependency.name,
            found: groups
              .nearest(handle, dependency.type_id)
              .map(|found| found.id),
          })
          .collect(),
      });
    }
  }
  checked
}
