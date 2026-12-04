use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_gfx::scene::SOUND_EXTENSIONS;

/// Music tracks, kept in the content folder's `music` folder and named by their path in the content folder
/// (`music/district.mp3`). [`SoundSystem::play_music`](crate::SoundSystem::play_music) plays one by name.
///
/// Music is often kept out of the game's repository. The `music` folder can be a link to wherever it's kept, and it's
/// followed when tracks are listed.
pub struct Music;

impl Resource for Music {
  type Item = Arc<[u8]>;
  const NAME: &'static str = "music track";
  const EXTENSIONS: &'static [&'static str] = &SOUND_EXTENSIONS;
  const FOLDER: &'static str = "music";
}
