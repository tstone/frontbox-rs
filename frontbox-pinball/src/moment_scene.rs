use frontbox_core::prelude::*;
use frontbox_scene::{Completes, PlayableScene, Scene, Scenes};

/// The scene named `name` that frontbox comes with for a moment (the activity menu opening), to play when the app
/// gives a system no scene of its own. `None`, quietly, for an app without it: one that hasn't added the bundle
/// (`frontbox_display::add_bundle`). One that's there and can't be played is logged.
pub(crate) fn moment_scene(resources: &Resources, name: &str) -> Option<PlayableScene<Completes>> {
  resources.find::<Scenes>(name).ok()?;
  let scene = match Scene::open(resources, name) {
    Ok(scene) => scene,
    Err(error) => {
      log::error!(target: "frontbox::display", "Couldn't open {name}: {error}");
      return None;
    }
  };
  PlayableScene::completing(scene)
    .inspect_err(
      |error| log::error!(target: "frontbox::display", "{name} can't be played: {error}"),
    )
    .ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn each_moment_frontbox_comes_with_can_be_played() {
    let resources = crate::scenes::bundle();
    for name in [
      crate::MENU_OPENED_SCENE,
      crate::ACTIVITY_CHOSEN_SCENE,
      crate::NEXT_HIGHLIGHTED_SCENE,
      crate::PREVIOUS_HIGHLIGHTED_SCENE,
      crate::MENU_CLOSED_SCENE,
      crate::START_REFUSED_SCENE,
    ] {
      let scene = moment_scene(&resources, name).unwrap_or_else(|| panic!("{name}"));
      assert_eq!(scene.scene().sound_names().count(), 1, "{name}");
    }
  }

  #[test]
  fn an_app_without_the_bundle_has_none() {
    assert!(moment_scene(&Resources::without_folder(), crate::MENU_OPENED_SCENE).is_none());
  }
}
