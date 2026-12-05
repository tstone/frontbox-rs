use frontbox_core::prelude::*;
use frontbox_display::prelude::*;
use frontbox_widgets::{Carousel, CarouselPage, Side};

use crate::jukebox::{Jukebox, JukeboxView};
use crate::scenes::open_scene;

const JUKEBOX_SCENE: &str = "frontbox/128x32/jukebox.scene";

/// The scenes a song is shown with, unless the system is given others
const SONG_SCENES: [&str; 3] = [
  "frontbox/128x32/jukebox/beats.scene",
  "frontbox/128x32/jukebox/equalizer.scene",
  "frontbox/128x32/jukebox/pulse.scene",
];

/// How long the pages stay up over a song after the highlight last moved
const PAGES_SHOWN_FOR: Duration = Duration::from_secs(5);

/// Shows the jukebox while it runs, as a [`Carousel`] with a page for each track: `frontbox/128x32/jukebox.scene`
/// unless [`page_scene`](Self::page_scene) names another, with the highlighted track's title and artist, where it is
/// in the list, and whether it's the one playing. Moving to the next track turns the next page in from the right, and
/// the one before from the left. It only draws: `JukeboxSystem` runs the jukebox, and this shows the [`Jukebox`] state
/// it publishes.
///
/// Each time a track starts, one of its [song scenes](Self::song_scenes) is picked at random, never the same one twice
/// in a row, and plays in place of the pages until the track stops. The bundled ones are in
/// `frontbox/128x32/jukebox/`, and keep time with the music: they're aligned to its beats, and follow its bands.
/// Moving the highlight brings the pages back over it, and they go again 5 seconds after it last moved.
///
/// The page, the song scenes, and the carousel's frame name the display they're drawn on. A game replaces any of them
/// by putting its own file under the same name in its content folder, or names others with
/// [`page_scene`](Self::page_scene), [`song_scenes`](Self::song_scenes), and [`carousel`](Self::carousel).
///
/// ```rust,ignore
/// app.system(JukeboxScreenSystem::new().z(10));
/// ```
pub struct JukeboxScreenSystem {
  page_scene: &'static str,
  song_scenes: Vec<String>,
  z: i8,
  carousel: Carousel,
  /// Where the track shown is in the list, and what its page was sent. `None` while no page is up.
  shown: Option<(usize, Vec<(&'static str, Value)>)>,
  /// Where the highlight was when the state last changed
  highlighted: Option<usize>,
  song: Option<SongShown>,
  /// Where the last song scene picked is in `song_scenes`, so the next is another
  last_song_scene: Option<usize>,
  /// The pages are up over a song since the highlight moved, until this timer runs out
  pages_timer: Option<u64>,
}

impl JukeboxScreenSystem {
  pub fn new() -> Self {
    Self {
      page_scene: JUKEBOX_SCENE,
      song_scenes: SONG_SCENES.map(String::from).to_vec(),
      z: 0,
      carousel: Carousel::new(),
      shown: None,
      highlighted: None,
      song: None,
      last_song_scene: None,
      pages_timer: None,
    }
  }

  /// The scene for a track's page, by name, in place of the bundled one. It's sent the same variables.
  pub fn page_scene(mut self, name: &'static str) -> Self {
    self.page_scene = name;
    self
  }

  /// The scenes a track that's playing is shown with, by name, in place of the bundled ones: one is picked at random
  /// each time a track starts. Each is sent the track's `title` and `artist`, and plays until the track stops, so one
  /// that repeats suits it. Give one a tempo and align it to beats to keep time with the music. None leaves the pages
  /// up while a track plays.
  pub fn song_scenes<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
    self.song_scenes = names.into_iter().map(Into::into).collect();
    self
  }

  /// The carousel the pages are shown in, in place of one with the bundled frame: for another frame or page size. It's
  /// drawn at the jukebox's [`z`](Self::z).
  pub fn carousel(mut self, carousel: Carousel) -> Self {
    self.carousel = carousel;
    self
  }

  /// Draws the jukebox at `z` among everything on the display. 0 unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Shows `view`, or nothing for `None`
  fn show(&mut self, view: Option<&JukeboxView>, ctx: &SystemContext) {
    let Some(view) = view else {
      self.carousel.clear(ctx);
      self.shown = None;
      self.highlighted = None;
      self.stop_song(ctx);
      return;
    };

    if self.song.as_ref().map(|song| song.track) != view.playing {
      self.stop_song(ctx);
      if let Some(track) = view.playing {
        self.start_song(view, track, ctx);
      }
    } else if self.song.is_some() && self.highlighted.is_some_and(|at| at != view.highlighted) {
      // the pages come back over the song while the highlight moves
      ctx.timers.cancel(self.pages_timer.take());
      self.pages_timer = Some(ctx.timers.start(PagesTimedOut, PAGES_SHOWN_FOR.once()));
    }
    self.highlighted = Some(view.highlighted);

    match self.song.is_some() && self.pages_timer.is_none() {
      true => self.hide_pages(ctx),
      false => self.show_page(view, ctx),
    }
  }

  /// Shows the page for the highlighted track in `view`, turning to it from the one shown
  fn show_page(&mut self, view: &JukeboxView, ctx: &SystemContext) {
    let at = view.highlighted;
    let shown = Some((at, page_variables(view)));
    if shown == self.shown {
      return;
    }

    let page = shown
      .iter()
      .flat_map(|(_, variables)| variables.iter().cloned())
      .fold(CarouselPage::new(self.page_scene), |page, (name, value)| {
        page.variable(name, value)
      });
    self.carousel.show_arrows(view.tracks.len() > 1);
    match &self.shown {
      Some((from, _)) if *from != at => {
        let side = turned_from(*from, at, view.tracks.len());
        self.carousel.turn_to(page, side, ctx);
      }
      _ => self.carousel.show(page, ctx),
    }
    self.shown = shown;
  }

  fn hide_pages(&mut self, ctx: &SystemContext) {
    self.carousel.clear(ctx);
    self.shown = None;
  }

  /// Plays a song scene picked at random for `track` in `view`, if there are any that open
  fn start_song(&mut self, view: &JukeboxView, track: usize, ctx: &SystemContext) {
    let Some(picked) =
      pick_song_scene(self.song_scenes.len(), self.last_song_scene, rand::random())
    else {
      return;
    };
    self.last_song_scene = Some(picked);
    let name = &self.song_scenes[picked];
    let Some(scene) = open_scene(&ctx.resources, name, SONG_SENDS, self.z) else {
      return;
    };
    let playing = &view.tracks[track];
    log::debug!(target: "frontbox::jukebox", "Showing {} with {name}", playing.name);
    let scene = PlayableScene::new(scene)
      .variable("title", playing.title.as_str())
      .variable("artist", playing.artist.as_deref().unwrap_or_default());
    self.song = Some(SongShown {
      track,
      player: ScenePlayer::started(scene, ctx),
    });
    // a song that starts takes the display, over any pages
    ctx.timers.cancel(self.pages_timer.take());
  }

  fn stop_song(&mut self, ctx: &SystemContext) {
    if let Some(mut song) = self.song.take() {
      song.player.stop(ctx);
    }
    ctx.timers.cancel(self.pages_timer.take());
  }
}

impl Default for JukeboxScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for JukeboxScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the jukebox while a player runs it, and a scene with the music it plays")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    // the carousel opens the page when it's first shown; this reports a page that doesn't fit what's sent, up front
    open_scene(&ctx.resources, self.page_scene, JUKEBOX_SENDS, 0);
    for name in &self.song_scenes {
      open_scene(&ctx.resources, name, SONG_SENDS, 0);
    }
    self.carousel = std::mem::replace(&mut self.carousel, Carousel::new()).z(self.z);
    self.show(ctx.states.get::<Jukebox>().0.as_ref(), ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<Jukebox>>() {
      self.show(changed.to.0.as_ref(), ctx);
    } else if event.is::<PagesTimedOut>() {
      self.pages_timer = None;
      if self.song.is_some() {
        self.hide_pages(ctx);
      }
    }
  }
}

/// A song scene playing, for the track at `track` in the list
struct SongShown {
  track: usize,
  player: ScenePlayer,
}

/// Where in a list of `count` song scenes to pick one, from `roll` (any number), other than `last` when there's
/// another. `None` from an empty list.
fn pick_song_scene(count: usize, last: Option<usize>, roll: u32) -> Option<usize> {
  match (count, last) {
    (0, _) => None,
    (1, _) | (_, None) => Some(roll as usize % count),
    // one of the others: skips past the last one
    (_, Some(last)) => {
      let picked = roll as usize % (count - 1);
      Some(if picked >= last { picked + 1 } else { picked })
    }
  }
}

/// The side the page for track `to` comes round from, moving from track `from` among `count`. The next one along,
/// wrapping round from the last to the first, comes from the right, and any other from the left.
fn turned_from(from: usize, to: usize, count: usize) -> Side {
  match (from + 1) % count.max(1) == to {
    true => Side::Right,
    false => Side::Left,
  }
}

/// What the page is sent for the highlighted track in `view`
fn page_variables(view: &JukeboxView) -> Vec<(&'static str, Value)> {
  let track = view.highlighted_track();
  vec![
    ("title", Value::from(track.title.as_str())),
    (
      "artist",
      Value::from(track.artist.as_deref().unwrap_or_default()),
    ),
    (
      "position",
      Value::from(format!("{}/{}", view.highlighted + 1, view.tracks.len()).as_str()),
    ),
    (
      "playing",
      Value::Bool(view.playing == Some(view.highlighted)),
    ),
  ]
}

const JUKEBOX_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "title",
      sent_as: VariableType::Text,
      values: &[],
      about: "The highlighted track's title, or its file name without one",
    },
    SentVariable {
      name: "artist",
      sent_as: VariableType::Text,
      values: &[],
      about: "Who made the highlighted track. Empty when its track file doesn't say.",
    },
    SentVariable {
      name: "position",
      sent_as: VariableType::Text,
      values: &[],
      about: "Where the highlighted track is in the list, e.g. 3/12",
    },
    SentVariable {
      name: "playing",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether the highlighted track is the one playing",
    },
  ],
};

const SONG_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "title",
      sent_as: VariableType::Text,
      values: &[],
      about: "The playing track's title, or its file name without one",
    },
    SentVariable {
      name: "artist",
      sent_as: VariableType::Text,
      values: &[],
      about: "Who made the playing track. Empty when its track file doesn't say.",
    },
  ],
};

/// Sent to itself when the pages have been up over a song for long enough
#[derive(serde::Serialize, Event)]
struct PagesTimedOut;

#[cfg(test)]
mod tests {
  use frontbox_scene::SceneSystem;

  use super::*;
  use crate::jukebox::JukeboxTrack;

  fn track(title: &str, artist: Option<&str>) -> JukeboxTrack {
    JukeboxTrack {
      name: format!("music/{title}.mp3"),
      title: title.to_string(),
      artist: artist.map(str::to_string),
    }
  }

  fn view(highlighted: usize, playing: Option<usize>) -> JukeboxView {
    JukeboxView {
      tracks: vec![track("Wonder", Some("INZO")), track("district", None)],
      highlighted,
      playing,
    }
  }

  fn sent(variables: &[(&'static str, Value)], name: &str) -> Value {
    variables
      .iter()
      .find(|(sent, _)| *sent == name)
      .map(|(_, value)| value.clone())
      .unwrap_or_else(|| panic!("{name} isn't sent"))
  }

  #[test]
  fn the_bundled_scene_fits_what_is_sent() {
    let resources = crate::scenes::bundle();
    assert_eq!(
      JUKEBOX_SENDS.check(&Scene::open(&resources, JUKEBOX_SCENE).unwrap()),
      []
    );
  }

  #[test]
  fn the_bundled_song_scenes_fit_what_is_sent_and_keep_time_with_the_music() {
    let resources = crate::scenes::bundle();
    for name in SONG_SCENES {
      let scene = Scene::open(&resources, name).unwrap();
      assert_eq!(SONG_SENDS.check(&scene), [], "{name}");
      let timing = scene.timing.unwrap();
      assert!(timing.tempo.is_some() && timing.aligned_to_beats, "{name}");
    }
  }

  #[test]
  fn a_song_scene_is_never_the_one_before() {
    assert_eq!(pick_song_scene(0, None, 7), None);
    assert_eq!(pick_song_scene(1, Some(0), 7), Some(0));
    assert_eq!(pick_song_scene(3, None, 7), Some(1));
    for roll in 0..10 {
      let picked = pick_song_scene(3, Some(1), roll).unwrap();
      assert!(picked != 1 && picked < 3);
    }
  }

  #[test]
  fn the_page_shows_the_highlighted_track() {
    let variables = page_variables(&view(0, Some(0)));
    assert_eq!(sent(&variables, "title"), Value::from("Wonder"));
    assert_eq!(sent(&variables, "artist"), Value::from("INZO"));
    assert_eq!(sent(&variables, "position"), Value::from("1/2"));
    assert_eq!(sent(&variables, "playing"), Value::Bool(true));

    let variables = page_variables(&view(1, Some(0)));
    assert_eq!(sent(&variables, "artist"), Value::from(""));
    assert_eq!(sent(&variables, "position"), Value::from("2/2"));
    assert_eq!(sent(&variables, "playing"), Value::Bool(false));
  }

  #[test]
  fn it_shows_while_the_jukebox_runs() {
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.set_resources(crate::scenes::bundle());

    let mut system = JukeboxScreenSystem::new();
    system.on_spawn(&context.sys_ctx());
    assert!(!system.carousel.is_shown());

    let changed = |to: Option<JukeboxView>| StateChanged {
      from: Jukebox(None),
      to: Jukebox(to),
    };
    system.on_event(&changed(Some(view(1, None))), &context.sys_ctx());
    assert!(system.carousel.is_shown());
    assert_eq!(system.shown.as_ref().unwrap().0, 1);

    system.on_event(&changed(None), &context.sys_ctx());
    assert!(!system.carousel.is_shown());
  }

  #[test]
  fn a_song_scene_plays_in_place_of_the_pages_until_the_highlight_moves() {
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.set_resources(crate::scenes::bundle());
    let mut system = JukeboxScreenSystem::new();
    system.on_spawn(&context.sys_ctx());
    let changed = |to: Option<JukeboxView>| StateChanged {
      from: Jukebox(None),
      to: Jukebox(to),
    };

    system.on_event(&changed(Some(view(0, None))), &context.sys_ctx());
    system.on_event(&changed(Some(view(0, Some(0)))), &context.sys_ctx());
    assert_eq!(system.song.as_ref().map(|song| song.track), Some(0));
    assert!(!system.carousel.is_shown());

    // browsing brings the pages back over the song, until they time out
    system.on_event(&changed(Some(view(1, Some(0)))), &context.sys_ctx());
    assert!(system.carousel.is_shown());
    assert!(system.song.is_some());
    system.on_event(&PagesTimedOut, &context.sys_ctx());
    assert!(!system.carousel.is_shown());

    // another track gets a scene of its own; stopping it brings the pages back
    let first = system.last_song_scene;
    system.on_event(&changed(Some(view(1, Some(1)))), &context.sys_ctx());
    assert_eq!(system.song.as_ref().map(|song| song.track), Some(1));
    assert_ne!(system.last_song_scene, first);
    system.on_event(&changed(Some(view(1, None))), &context.sys_ctx());
    assert!(system.song.is_none());
    assert!(system.carousel.is_shown());
  }
}
