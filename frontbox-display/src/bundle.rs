use frontbox_core::prelude::*;
use frontbox_scene::{Fonts, GAME_PALETTE, Palettes, Scenes, Sounds};

use crate::{bundled_fonts, bundled_scenes, bundled_sounds};

/// Adds the fonts, sounds, scenes, and palettes this crate comes with to an app's resources. An app that uses any of
/// them calls this once while it's built:
///
/// - The pixel fonts, as `frontbox/fonts/<name>.ttf`
/// - The sounds for buttons and menus, as `frontbox/sounds/<name>.mp3` ([`bundled_sounds`](crate::bundled_sounds)).
///   Any scene can play them, and they show in the scene editor's list of sounds.
/// - The screens its systems and frontbox-pinball's show, and the frame frontbox-widgets' `DmdCarousel` draws its pages
///   in, as `frontbox/<size>/...`
/// - The scenes frontbox-pinball plays at a moment (the activity menu opening), as `frontbox/moments/...`. Each only
///   plays a sound, so they suit any display.
/// - The game's palette, `palette.hex`, as Jehkoba32 by Jehkoba (from Lospec): saturated colors all around the hue
///   circle, which suit LEDs, with a ramp of dark blues for the DMD. A game's own `palette.hex` replaces it.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # let mut app = App::new(BootConfig { config_path: None, ..Default::default() });
/// frontbox_display::add_bundle(app.resources());
/// ```
///
/// A file at the same path in the app's content folder is used in one's place, so a game can change how a framework
/// screen looks or what a button sounds like.
pub fn add_bundle(resources: &mut Resources) {
  for (name, font) in bundled_fonts::fonts() {
    resources.add::<Fonts>(name, font);
  }
  for (name, sound) in bundled_sounds::sounds() {
    resources.add::<Sounds>(name, sound.into());
  }
  for (name, source) in bundled_scenes::scenes() {
    resources.add::<Scenes>(name, source.into());
  }
  let palette =
    Palettes::load(GAME_PALETTE, DEFAULT_PALETTE.into()).expect("the default palette reads");
  resources.add::<Palettes>(GAME_PALETTE, palette);
}

/// The game's palette until its content folder has its own
const DEFAULT_PALETTE: &str = include_str!("../assets/palettes/jehkoba32.hex");

/// What to add to an error about scene `name` that couldn't be opened, for one that [`add_bundle`] would have added
pub fn bundle_hint(name: &str) -> &'static str {
  match name.starts_with("frontbox/") {
    true => {
      ". The scenes and fonts frontbox comes with are added with frontbox_display::add_bundle(app.resources())"
    }
    false => "",
  }
}

/// Resources without a content folder, with what this crate comes with
#[cfg(test)]
pub(crate) fn bundle() -> Resources {
  let mut resources = Resources::without_folder();
  add_bundle(&mut resources);
  resources
}

#[cfg(test)]
mod tests {
  use frontbox_scene::Scene;

  use super::*;

  #[test]
  fn every_bundled_scene_opens_with_the_bundled_fonts() {
    let resources = bundle();
    assert_eq!(resources.names::<Fonts>().len(), 20);
    for (name, _) in bundled_scenes::scenes() {
      let scene = Scene::open(&resources, name).unwrap_or_else(|error| panic!("{error}"));
      for sound in scene.sound_names() {
        assert!(
          resources.find::<Sounds>(sound).is_ok(),
          "{name} plays {sound}"
        );
      }
    }
  }

  #[test]
  fn without_the_bundle_a_bundled_scene_says_how_to_add_it() {
    let name = "frontbox/128x32/points.scene";
    let error = Scene::open(&Resources::without_folder(), name).unwrap_err();
    assert_eq!(
      format!("{error}{}", bundle_hint(name)),
      "there's no scene \"frontbox/128x32/points.scene\": the app has no content folder. The scenes and fonts frontbox \
       comes with are added with frontbox_display::add_bundle(app.resources())"
    );
    assert_eq!(bundle_hint("dmd/mine.scene"), "");
  }
}
