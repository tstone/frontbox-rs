use std::cell::RefMut;

use frontbox_core::prelude::*;

use crate::{GameEndReason, GameManager, MachineCoordinator};

pub trait GameManagerExt {
  /// The running game manager, for calls not covered below. `None` if it isn't running, or is in use.
  fn game_manager(&self) -> Option<RefMut<'_, dyn GameManager>>;

  /// Adds a player. With no game running, one of the selected type starts. Returns whether a player was added. See
  /// `MachineCoordinator::add_player`.
  fn add_player(&self) -> bool;
  /// Ends the game in progress early. See `GameManager::quit_game`.
  fn quit_game(&self, reason: GameEndReason);
  /// The current player tilts. See `GameManager::tilt`.
  fn tilt(&self);

  /// Add points to the current player/team
  fn add_points(&self, points: u64);
  /// Set points multiplier for current player/team
  fn set_multiplier(&self, multiplier: f32);
  /// Clear points multiplier for current player/team
  fn clear_multiplier(&self);

  /// Give the current player an extra ball. See `GameManager::grant_extra_ball`.
  fn grant_extra_ball(&self) -> bool;
  /// Extra balls the current player has and hasn't used
  fn extra_balls(&self) -> u8;
}

impl<'a> GameManagerExt for SystemContext<'a> {
  fn game_manager(&self) -> Option<RefMut<'_, dyn GameManager>> {
    self.systems.get_dyn::<dyn GameManager>()
  }

  fn add_player(&self) -> bool {
    let ctx = self;
    if let Some(mut coordinator) = self.systems.get::<MachineCoordinator>() {
      return coordinator.add_player(ctx.into());
    }
    // no coordinator: a game manager on its own
    with_game_manager(self, |manager| manager.add_player(ctx.into())).unwrap_or(false)
  }

  fn add_points(&self, points: u64) {
    let ctx = self;
    with_game_manager(self, |manager| {
      manager.add_points(points, ctx.into());
    });
  }

  fn set_multiplier(&self, multiplier: f32) {
    with_game_manager(self, |manager| {
      manager.set_multiplier(multiplier);
    });
  }

  fn clear_multiplier(&self) {
    with_game_manager(self, |manager| {
      manager.clear_multiplier();
    });
  }

  fn quit_game(&self, reason: GameEndReason) {
    let ctx = self;
    with_game_manager(self, |manager| {
      manager.quit_game(reason, ctx.into());
    });
  }

  fn tilt(&self) {
    let ctx = self;
    with_game_manager(self, |manager| {
      manager.tilt(ctx.into());
    });
  }

  fn grant_extra_ball(&self) -> bool {
    let ctx = self;
    with_game_manager(self, |manager| manager.grant_extra_ball(ctx.into())).unwrap_or(false)
  }

  fn extra_balls(&self) -> u8 {
    with_game_manager(self, |manager| {
      manager
        .session()
        .map(|state| state.extra_balls(state.current_player()))
        .unwrap_or(0)
    })
    .unwrap_or(0)
  }
}

fn with_game_manager<T>(
  ctx: &SystemContext,
  f: impl FnOnce(&mut dyn GameManager) -> T,
) -> Option<T> {
  if let Some(mut system) = ctx.game_manager() {
    Some(f(&mut *system))
  } else {
    log::error!(target: "frontbox::game_manager", "The game manager is not running.");
    None
  }
}
