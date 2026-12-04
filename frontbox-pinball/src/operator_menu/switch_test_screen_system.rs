use frontbox_core::prelude::*;
use frontbox_scene::prelude::*;

use crate::operator_menu::{SwitchTestSystem, SwitchTestView};

const SWITCH_TEST_SCENE: &str = "frontbox/128x32/switch_test.scene";

/// Shows the switch test while it runs: `frontbox/128x32/switch_test.scene` unless [`scene`](Self::scene) names
/// another, with the switch that changed last, and whether it closed or opened, each in its own color. It only draws:
/// [`SwitchTestSystem`] runs the test, and this shows its [`view`](SwitchTestSystem::view).
///
/// The scene names the display it's drawn on. A game changes how the test looks by putting its own file under the
/// scene's name in its content folder, or by naming another scene.
///
/// ```rust,ignore
/// app.system(SwitchTestSystem::new());
/// app.system(SwitchTestScreenSystem::new());
/// ```
pub struct SwitchTestScreenSystem {
  scene: &'static str,
  z: i8,
  player: Option<ScenePlayer>,
  /// The view last shown. `None` while the test isn't running.
  last: Option<SwitchTestView>,
}

impl SwitchTestScreenSystem {
  pub fn new() -> Self {
    Self {
      scene: SWITCH_TEST_SCENE,
      z: i8::MAX,
      player: None,
      last: None,
    }
  }

  /// The scene the test is shown with, by name, in place of the bundled one. It's sent the same variables.
  pub fn scene(mut self, name: &'static str) -> Self {
    self.scene = name;
    self
  }

  /// Draws the test at `z` among everything on the display. It's on top of everything unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }
}

impl Default for SwitchTestScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for SwitchTestScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the switch test while an operator runs it")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    match Scene::open(&ctx.resources, self.scene) {
      Ok(mut scene) => {
        SWITCH_TEST_SENDS.log_mismatches(self.scene, &scene);
        scene
          .layers
          .iter_mut()
          .filter_map(SceneLayer::as_display_mut)
          .for_each(|layer| layer.z = self.z);
        self.player = Some(ScenePlayer::new(PlayableScene::new(scene)));
      }
      Err(error) => log::error!(
        target: "frontbox::display",
        "The switch test can't be drawn: {error}{}",
        frontbox_display::bundle_hint(self.scene)
      ),
    }
  }

  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    let view = ctx
      .systems
      .with::<SwitchTestSystem, _>(|test| test.view())
      .flatten();
    if view == self.last {
      return;
    }
    self.last = view;
    let Some(player) = &mut self.player else {
      return;
    };
    let Some(view) = view else {
      player.stop(ctx);
      return;
    };
    let (switch, state) = variables(&view);
    player.set_variable("switch", switch, ctx);
    player.set_variable("state", state, ctx);
    let color = match view.last {
      Some(change) if !change.closed => "open",
      _ => "closed",
    };
    player.set_variable("state_color", Value::named(color), ctx);
    player.start(ctx);
  }
}

/// What the scene is sent for `view`: `switch` and `state`
fn variables(view: &SwitchTestView) -> (&'static str, &'static str) {
  match view.last {
    Some(change) => (change.name, if change.closed { "Closed" } else { "Open" }),
    None => ("Press a switch", ""),
  }
}

const SWITCH_TEST_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "switch",
      sent_as: VariableType::Text,
      values: &[],
      about: "The name of the switch that changed last, or a prompt to press one",
    },
    SentVariable {
      name: "state",
      sent_as: VariableType::Text,
      values: &[],
      about: "\"Closed\" or \"Open\", for the switch that changed last",
    },
    SentVariable {
      name: "state_color",
      sent_as: VariableType::Color,
      values: &["closed", "open"],
      about: "The color of `state`",
    },
  ],
};

#[cfg(test)]
mod tests {
  use super::*;
  use crate::operator_menu::SwitchChange;

  #[test]
  fn it_prompts_until_a_switch_changes() {
    let view = SwitchTestView {
      last: None,
      changes: 0,
    };
    assert_eq!(variables(&view), ("Press a switch", ""));
    let view = SwitchTestView {
      last: Some(SwitchChange {
        name: "sling",
        closed: true,
      }),
      changes: 1,
    };
    assert_eq!(variables(&view), ("sling", "Closed"));
  }

  #[test]
  fn the_bundled_scene_fits_what_is_sent() {
    let scene = Scene::open(&crate::scenes::bundle(), SWITCH_TEST_SCENE).unwrap();
    assert_eq!(SWITCH_TEST_SENDS.check(&scene), []);
  }
}
