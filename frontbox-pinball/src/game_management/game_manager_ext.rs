use std::cell::RefMut;

use frontbox_core::prelude::*;

use crate::{ExtraBallAward, GameEndReason, GameManager, GameSelectSystem};

pub trait GameManagerExt {
  /// The running game manager, for calls not covered below. `None` if it isn't running, or is in use.
  fn game_manager(&self) -> Option<RefMut<'_, dyn GameManager>>;

  /// Adds a player. With no game running, one of the selected type starts. Returns whether a player was added. See
  /// `GameSelectSystem::add_player`.
  fn add_player(&self) -> bool;
  /// Ends the game in progress early. See `GameManager::quit_game`.
  fn quit_game(&self, reason: GameEndReason);
  /// The current player tilts. See `GameManager::tilt`.
  fn tilt(&self);

  /// Give the current player an extra ball, or points in its place past the limit. See
  /// `GameManager::grant_extra_ball`.
  fn grant_extra_ball(&self) -> ExtraBallAward;
  /// Extra balls the current player has and hasn't used
  fn extra_balls(&self) -> u8;
}

impl<'a> GameManagerExt for SystemContext<'a> {
  fn game_manager(&self) -> Option<RefMut<'_, dyn GameManager>> {
    self.systems.get_dyn::<dyn GameManager>()
  }

  fn add_player(&self) -> bool {
    let ctx = self;
    if let Some(mut game_select) = self.systems.get::<GameSelectSystem>() {
      return game_select.add_player(ctx.into());
    }
    // no `GameSelectSystem`: a game manager on its own
    with_game_manager(self, |manager| manager.add_player(ctx.into())).unwrap_or(false)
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

  fn grant_extra_ball(&self) -> ExtraBallAward {
    let ctx = self;
    with_game_manager(self, |manager| manager.grant_extra_ball(ctx.into()))
      .unwrap_or(ExtraBallAward::Nothing)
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
