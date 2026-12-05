use frontbox_core::prelude::*;
use frontbox_display::prelude::*;
use frontbox_widgets::{Carousel, CarouselPage, Side};

use crate::jukebox::{Jukebox, JukeboxView};
use crate::scenes::open_scene;

const JUKEBOX_SCENE: &str = "frontbox/128x32/jukebox.scene";

/// Shows the jukebox while it runs, as a [`Carousel`] with a page for each track: `frontbox/128x32/jukebox.scene`
/// unless [`page_scene`](Self::page_scene) names another, with the highlighted track's title and artist, where it is
/// in the list, and whether it's the one playing. Moving to the next track turns the next page in from the right, and
/// the one before from the left. It only draws: `JukeboxSystem` runs the jukebox, and this shows the [`Jukebox`] state
/// it publishes.
///
/// The page and the carousel's frame name the display they're drawn on. A game replaces either by putting its own file
/// under the same name in its content folder, or names others with [`page_scene`](Self::page_scene) and
/// [`carousel`](Self::carousel).
///
/// ```rust,ignore
/// app.system(JukeboxScreenSystem::new().z(10));
/// ```
pub struct JukeboxScreenSystem {
  page_scene: &'static str,
  z: i8,
  carousel: Carousel,
  /// Where the track shown is in the list, and what its page was sent
  shown: Option<(usize, Vec<(&'static str, Value)>)>,
}

impl JukeboxScreenSystem {
  pub fn new() -> Self {
    Self {
      page_scene: JUKEBOX_SCENE,
      z: 0,
      carousel: Carousel::new(),
      shown: None,
    }
  }

  /// The scene for a track's page, by name, in place of the bundled one. It's sent the same variables.
  pub fn page_scene(mut self, name: &'static str) -> Self {
    self.page_scene = name;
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
      return;
    };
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
}

impl Default for JukeboxScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for JukeboxScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the jukebox while a player runs it")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    // the carousel opens the page when it's first shown; this reports a page that doesn't fit what's sent, up front
    open_scene(&ctx.resources, self.page_scene, JUKEBOX_SENDS, 0);
    self.carousel = std::mem::replace(&mut self.carousel, Carousel::new()).z(self.z);
    self.show(ctx.states.get::<Jukebox>().0.as_ref(), ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<Jukebox>>() {
      self.show(changed.to.0.as_ref(), ctx);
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
}
