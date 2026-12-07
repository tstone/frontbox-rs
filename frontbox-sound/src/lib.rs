//! # Frontbox Sound
//!
//! <div class="warning">Stability Level: Low</div>
//!
//! Frontbox includes `SoundSystem` that supports three types of sounds:
//!
//! ## Effects
//!
//! - Must be preloaded
//! - Can play unlimited at a time
//!
//! ## Callouts
//!
//! - Must be preloaded
//! - Can play one at a time
//! - Overlapping requests queue in the order they were asked for, unless a [`CalloutRequest`] says otherwise
//! - Automatically lowers volume on music track when playing
//! - [`CalloutCompleted`] says when a line is done with
//! - A line can be said by a scene ([`CalloutRequest::scene`]), for one that's seen as well as heard, such as a
//!   character whose light follows its voice. It waits its turn as any line does, and plays once the lead-in has. Its
//!   sound layers marked `callout` are the voice.
//!
//! ## Scene sounds
//!
//! - A scene's `Sound` layers name sounds in the app's resources: a file in its content folder, such as
//!   `sounds/zap.mp3`, or one code added, such as `frontbox/sounds/menu-up.mp3`
//! - Sounds code added are loaded when the system spawns. Files are loaded the first time a scene plays them, or
//!   ahead of time with [`SoundSystem::preload_scene`]
//! - [`SoundSystem::play_sound`] plays one by name without a scene
//! - Each plays at its layer's start time on the playback's clock, as an effect would. They're sent a tick ahead and
//!   started on the audio clock, so a start isn't rounded to a tick. A layer's volume that moves with the clock
//!   (keyframes, a modulator) is sent as points 10ms apart, and followed between them.
//! - A layer marked `callout` is a voice rather than an effect: it plays at the operator's callout volume, and the
//!   music is turned down while it plays
//!
//! ## Music
//!
//! - Tracks are the app's [`Music`]: files in the content folder's `music` folder, named by their path
//!   (`music/track1.mp3`). The folder can be a link to music kept elsewhere, such as out of the game's repository
//! - Loaded from disk into memory when played
//! - One plays at a time, looping until it's stopped or replaced, crossfading into the next and into itself on each
//!   loop
//! - [`MusicSystem`] decides which: systems ask for a track with a [`MusicPriority`] and the highest one plays, so a
//!   mode's music sits over a turn's and comes back when the mode releases it. What's playing is [`NowPlaying`].
//! - Given a scene with `MusicSystem::track_started_scene`, it plays that each time a track starts, sent the track's
//!   title and artist
//! - A track can be analyzed ahead of time ([`Music::analyze`]) into its loudness and the loudness of each octave, which
//!   any band comes from, and its tempo and first beat detected, kept in a file beside it (`music/district.analysis`),
//!   for what follows the music without decoding it
//! - A scene's envelope can follow the music playing ([`EnvelopeSource::Music`](frontbox_gfx::scene::EnvelopeSource)), by
//!   its loudness or any band, from each track's analysis. Through a crossfade, each track heard counts as loud as its
//!   fade has it.
//! - Where the music being heard is goes to the game as the [`MusicClock`](frontbox_scene::MusicClock) state, later by
//!   [`configs::SOUND_DELAY`] for the speakers, so scenes' modulators can keep time with its beats (`beats` on a
//!   modulator), at the tempo in its [`Track`] file. Through a crossfade, the beats follow the incoming track from
//!   halfway.
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! # use frontbox_sound::*;
//! # fn example(ctx: &SystemContext) {
//! let mut sound_system = ctx.systems.expect::<SoundSystem>();
//!
//! // typically done `on_spawn`
//! sound_system.preload("name", "/game/assets/sfx/example.wav");
//! sound_system.preload("multiball", "/game/assets/callouts/multiball.wav");
//!
//! sound_system.play_sfx("name");
//! sound_system.play_callout("multiball");
//! drop(sound_system);
//!
//! ctx.request_music("music/track1.mp3", MusicPriority::BASE);
//! // crossfades into this until it's released
//! ctx.request_music("music/track2.mp3", MusicPriority::MODE);
//! # }
//! ```

mod callout;
pub mod configs;
mod music;
mod music_system;
mod music_system_ext;
mod sound_manager;
mod sound_system;
mod sound_system_ext;

pub use callout::CalloutRequest;
pub use music::{Music, Track};
pub use music_system::*;
pub use music_system_ext::*;
pub use sound_system::*;
pub use sound_system_ext::*;

use std::borrow::Cow;

use frontbox_core::prelude::*;

/// The name a sound is preloaded and played by: a constant in the game's code, or a name from a scene
pub type SoundKey = Cow<'static, str>;

/// A callout is done with, whether it was said or not. It isn't said if a higher priority replaced it, it waited longer
/// than its `max_wait`, or it couldn't be played. So anything waiting on a line, like a mode's intro, always hears back.
#[derive(serde::Serialize, Event, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalloutCompleted {
  pub key: &'static str,
  pub played: bool,
}
