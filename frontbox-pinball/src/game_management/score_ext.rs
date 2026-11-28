use std::cell::RefMut;

use frontbox_core::prelude::*;

use crate::ScoreSystem;

pub trait ScoreExt {
  /// The game's `ScoreSystem`, for reading scores and for calls not covered below. `None` if it isn't running, or is
  /// in use.
  fn score_system(&self) -> Option<RefMut<'_, ScoreSystem>>;

  /// Add points to the team that's up. See `ScoreSystem::add_points`.
  fn add_points(&self, points: u64);
  /// Set the points multiplier for the team that's up
  fn set_multiplier(&self, multiplier: f32);
  /// Clear the points multiplier for the team that's up
  fn clear_multiplier(&self);
}

impl<'a> ScoreExt for SystemContext<'a> {
  fn score_system(&self) -> Option<RefMut<'_, ScoreSystem>> {
    self.systems.get::<ScoreSystem>()
  }

  fn add_points(&self, points: u64) {
    let ctx = self;
    with_score_system(self, |score| score.add_points(points, ctx.into()));
  }

  fn set_multiplier(&self, multiplier: f32) {
    with_score_system(self, |score| score.set_multiplier(multiplier));
  }

  fn clear_multiplier(&self) {
    with_score_system(self, |score| score.clear_multiplier());
  }
}

fn with_score_system(ctx: &SystemContext, f: impl FnOnce(&mut ScoreSystem)) {
  if let Some(mut score) = ctx.score_system() {
    f(&mut score);
  } else {
    log::error!(target: "frontbox::score", "The score system is not running.");
  }
}
