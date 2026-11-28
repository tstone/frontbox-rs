use frontbox_core::prelude::*;
use frontbox_display::prelude::*;

use crate::ActivityMenu;
use crate::dmd::open_scene;

const ACTIVITY_MENU_SCENE: &str = "frontbox/128x32/activity_menu.scene";

/// Shows the activity menu on the DMD while it's open: `frontbox/128x32/activity_menu.scene`, with the highlighted
/// activity's name and where it is in the list. It only draws: `MachineCoordinator` runs the menu, and this shows the
/// `ActivityMenu` state it publishes. A game replaces the scene by putting its own file under the same name in its
/// content folder.
///
/// ```rust,ignore
/// app.system(DmdActivityMenuSystem::new().z(10));
/// ```
pub struct DmdActivityMenuSystem {
  z: i8,
  scene: Option<ScenePlayer>,
  /// The variables last sent, so they're only sent again when they change
  sent: Vec<(String, Value)>,
}

impl DmdActivityMenuSystem {
  pub fn new() -> Self {
    Self {
      z: 0,
      scene: None,
      sent: Vec::new(),
    }
  }

  /// Draws the menu at `z` among everything on the display, which wants to be above the attract screens. 0 unless this
  /// says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Shows `menu` if it's open, and nothing if it isn't
  fn show(&mut self, menu: &ActivityMenu, ctx: &SystemContext) {
    let Some(scene) = &mut self.scene else {
      return;
    };
    let variables = menu_variables(menu);
    if variables.is_empty() {
      scene.stop(ctx);
      self.sent.clear();
      return;
    }
    if variables != self.sent {
      for (name, value) in &variables {
        scene.set_variable(name.clone(), value.clone(), ctx);
      }
      self.sent = variables;
    }
    scene.start(ctx);
  }
}

impl Default for DmdActivityMenuSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for DmdActivityMenuSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the activity menu on the DMD while it's open")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.scene = open_scene(&ctx.resources, ACTIVITY_MENU_SCENE, MENU_SENDS, self.z)
      .map(|scene| ScenePlayer::new(PlayableScene::new(scene)));
    self.show(&ctx.states.get::<ActivityMenu>(), ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<ActivityMenu>>() {
      self.show(&changed.to, ctx);
    }
  }
}

/// What the menu scene is sent for `menu`. Nothing while it's closed.
fn menu_variables(menu: &ActivityMenu) -> Vec<(String, Value)> {
  let (Some(highlighted), Some(at)) = (menu.highlighted, menu.highlighted_index()) else {
    return Vec::new();
  };
  vec![
    ("name".to_string(), Value::from(highlighted.name())),
    (
      "position".to_string(),
      Value::from(format!("{} of {}", at + 1, menu.activities.len())),
    ),
  ]
}

const MENU_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "name",
      sent_as: VariableType::Text,
      values: &[],
      about: "The name of the highlighted activity, e.g. Standard",
    },
    SentVariable {
      name: "position",
      sent_as: VariableType::Text,
      values: &[],
      about: "Where the highlighted activity is among them all, e.g. 2 of 5",
    },
  ],
};

#[cfg(test)]
mod tests {
  use frontbox_scene::SceneSystem;

  use super::*;
  use crate::Activity;

  fn menu(highlighted: Option<Activity>) -> ActivityMenu {
    ActivityMenu {
      activities: vec![
        Activity::Game("Standard"),
        Activity::Entertainment("Jukebox"),
      ],
      highlighted,
    }
  }

  #[test]
  fn the_bundled_scene_fits_what_is_sent() {
    let resources = crate::dmd::bundle();
    assert_eq!(
      MENU_SENDS.check(&Scene::open(&resources, ACTIVITY_MENU_SCENE).unwrap()),
      []
    );
  }

  #[test]
  fn the_highlighted_activity_is_shown_while_the_menu_is_open() {
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.set_resources(crate::dmd::bundle());

    let mut dmd = DmdActivityMenuSystem::new();
    dmd.on_spawn(&context.sys_ctx());
    assert!(!dmd.scene.as_ref().unwrap().is_started());

    let changed = |to| StateChanged {
      from: menu(None),
      to,
    };
    dmd.on_event(
      &changed(menu(Some(Activity::Entertainment("Jukebox")))),
      &context.sys_ctx(),
    );
    assert!(dmd.scene.as_ref().unwrap().is_started());
    assert_eq!(
      dmd.sent,
      [
        ("name".to_string(), Value::from("Jukebox")),
        ("position".to_string(), Value::from("2 of 2")),
      ]
    );

    dmd.on_event(&changed(menu(None)), &context.sys_ctx());
    assert!(!dmd.scene.as_ref().unwrap().is_started());
  }
}
