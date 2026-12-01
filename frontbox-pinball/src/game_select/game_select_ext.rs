use frontbox_core::prelude::*;

use crate::GameSelectSystem;

pub trait GameSelectExt {
  /// Makes the game type named `name` the one the next game is. See `GameSelectSystem::select_game_type`.
  fn select_game_type(&self, name: &str) -> bool;

  /// Opens the menu a player picks a game type or another activity from. Returns whether it opened: it doesn't while
  /// the machine is doing something. See `GameSelectSystem::open_menu`.
  fn open_activity_menu(&self) -> bool;
}

impl<'a> GameSelectExt for SystemContext<'a> {
  fn select_game_type(&self, name: &str) -> bool {
    let ctx = self;
    self
      .systems
      .with::<GameSelectSystem, _>(|game_select| game_select.select_game_type(name, ctx.into()))
      .unwrap_or(false)
  }

  fn open_activity_menu(&self) -> bool {
    let ctx = self;
    self
      .systems
      .with::<GameSelectSystem, _>(|game_select| game_select.open_menu(ctx.into()))
      .unwrap_or(false)
  }
}
