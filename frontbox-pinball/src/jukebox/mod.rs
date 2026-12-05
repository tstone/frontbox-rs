//! A jukebox: a program a player picks from the program menu that plays any of the game's music tracks.
//!
//! `JukeboxSystem` holds the [`MachineProgram`] slot while it runs, takes the buttons, and asks `MusicSystem` for the
//! track that's playing. It draws nothing: it publishes [`Jukebox`], and `JukeboxScreenSystem` shows it.
//!
//! ```rust,ignore
//! app.system(MusicSystem::new());
//! app.system(
//!   JukeboxSystem::new()
//!     .switches(SwitchQ::name("left_flipper_button"), SwitchQ::name("right_flipper_button"), SwitchQ::name("start"))
//!     .ends_when_held(SwitchQ::names(["left_flipper_button", "right_flipper_button"]), Duration::from_secs(1)),
//! );
//! app.system(JukeboxScreenSystem::new().z(10));
//! app.system(GameSelectSystem::new("Standard").menu_program(JukeboxSystem::menu_program()));
//! ```

mod jukebox_screen_system;
mod jukebox_system;

pub use jukebox_screen_system::*;
pub use jukebox_system::*;

use frontbox_core::prelude::*;

/// What the jukebox shows, set by `JukeboxSystem`. `None` while it isn't running. Read it with
/// `ctx.states.get::<Jukebox>()`, or watch `StateChanged<Jukebox>`.
#[derive(State, Serialize, Debug, Default, Clone, PartialEq)]
pub struct Jukebox(pub Option<JukeboxView>);

/// What a running jukebox shows, in the [`Jukebox`] state
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct JukeboxView {
  /// Every music track, in the order they're listed in
  pub tracks: Vec<JukeboxTrack>,
  /// Where the highlighted one is in `tracks`
  pub highlighted: usize,
  /// Where the one playing is in `tracks`. `None` until one is played.
  pub playing: Option<usize>,
}

impl JukeboxView {
  pub fn highlighted_track(&self) -> &JukeboxTrack {
    &self.tracks[self.highlighted]
  }
}

/// A music track the jukebox lists
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct JukeboxTrack {
  /// Its name as music, such as `music/district.mp3`
  pub name: String,
  /// The title from its track file, or its file name without the folder or extension
  pub title: String,
  /// From its track file, when it says
  pub artist: Option<String>,
}
