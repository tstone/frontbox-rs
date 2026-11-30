mod shot_system;

pub use shot_system::*;

use std::marker::PhantomData;

use frontbox_core::prelude::*;

// -- Shot Events --
// Generic over the shot's marker type, as `ShotSystem` is, so `ShotHit<LeftOrbit>` is only ever the left orbit's.

/// The ball made the shot: its switch closed during a turn, and wasn't ignored as a repeat or a ball coming in from the
/// back.
#[derive(serde::Serialize, Event)]
pub struct ShotHit<S> {
  #[serde(skip)]
  shot: PhantomData<fn() -> S>,
}

impl<S> ShotHit<S> {
  pub fn new() -> Self {
    Self { shot: PhantomData }
  }
}
