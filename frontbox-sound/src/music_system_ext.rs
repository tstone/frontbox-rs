use frontbox_core::prelude::SystemContext;

use crate::*;

/// Music requests from a system's context, held by that system
pub trait MusicSystemExt {
  /// See [`MusicSystem::request`]
  fn request_music(&self, track: &str, priority: MusicPriority);
  /// See [`MusicSystem::release`]
  fn release_music(&self);
}

impl<'a> MusicSystemExt for SystemContext<'a> {
  fn request_music(&self, track: &str, priority: MusicPriority) {
    with_music_system(self, |music| music.request(self.id(), track, priority));
  }

  fn release_music(&self) {
    with_music_system(self, |music| music.release(self.id()));
  }
}

fn with_music_system(ctx: &SystemContext, f: impl FnOnce(&mut MusicSystem)) {
  if let Some(mut system) = ctx.systems.get::<MusicSystem>() {
    f(&mut system);
  } else {
    log::error!(target: "frontbox::sound", "MusicSystem not running.");
  }
}
