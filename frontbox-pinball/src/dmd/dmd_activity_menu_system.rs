use frontbox_core::prelude::*;
use frontbox_display::prelude::*;
use frontbox_widgets::{CarouselPage, DmdCarousel, Side};

use crate::ActivityMenu;
use crate::dmd::open_scene;

const ACTIVITY_MENU_SCENE: &str = "frontbox/128x32/activity_menu.scene";

/// Shows the activity menu on the DMD while it's open, as a [`DmdCarousel`] with a page for each activity:
/// `frontbox/128x32/activity_menu.scene`, with the activity's name and the line about it it was registered with. Moving
/// to the next
/// activity turns the next page in from the right, and the one before from the left. It only draws: `MachineCoordinator`
/// runs the menu, and this shows the `ActivityMenu` state it publishes. A game replaces the page, or the carousel's
/// frame, by putting its own file under the same name in its content folder.
///
/// ```rust,ignore
/// app.system(DmdActivityMenuSystem::new().z(10));
/// ```
pub struct DmdActivityMenuSystem {
  carousel: DmdCarousel,
  /// Where the activity shown is in the list, and what its page was sent
  shown: Option<(usize, Vec<(String, Value)>)>,
}

impl DmdActivityMenuSystem {
  pub fn new() -> Self {
    Self {
      carousel: DmdCarousel::new(),
      shown: None,
    }
  }

  /// Draws the menu at `z` among everything on the display, which wants to be above the attract screens. 0 unless this
  /// says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.carousel = DmdCarousel::new().z(z);
    self
  }

  /// Shows `menu` if it's open, and nothing if it isn't
  fn show(&mut self, menu: &ActivityMenu, ctx: &SystemContext) {
    let (variables, Some(at)) = (menu_variables(menu), menu.highlighted_index()) else {
      self.carousel.clear(ctx);
      self.shown = None;
      return;
    };
    let shown = Some((at, variables.clone()));
    if shown == self.shown {
      return;
    }

    let page = variables.into_iter().fold(
      CarouselPage::new(ACTIVITY_MENU_SCENE),
      |page, (name, value)| page.variable(name, value),
    );
    self.carousel.show_arrows(menu.activities.len() > 1);
    match &self.shown {
      Some((from, _)) if *from != at => {
        let side = turned_from(*from, at, menu.activities.len());
        self.carousel.turn_to(page, side, ctx);
      }
      _ => self.carousel.show(page, ctx),
    }
    self.shown = shown;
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
    // the carousel opens the page when it's first shown; this reports a page that doesn't fit what's sent, up front
    open_scene(&ctx.resources, ACTIVITY_MENU_SCENE, MENU_SENDS, 0);
    self.show(&ctx.states.get::<ActivityMenu>(), ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<ActivityMenu>>() {
      self.show(&changed.to, ctx);
    }
  }
}

/// The side the page for activity `to` comes round from, moving from activity `from` among `count`. The next one along,
/// wrapping round from the last to the first, comes from the right, and any other from the left.
fn turned_from(from: usize, to: usize, count: usize) -> Side {
  match (from + 1) % count.max(1) == to {
    true => Side::Right,
    false => Side::Left,
  }
}

/// What the menu scene is sent for `menu`. Nothing while it's closed.
fn menu_variables(menu: &ActivityMenu) -> Vec<(String, Value)> {
  let Some(highlighted) = menu.highlighted else {
    return Vec::new();
  };
  let description = menu.description(highlighted).unwrap_or_default();
  vec![
    ("name".to_string(), Value::from(highlighted.name())),
    ("description".to_string(), Value::from(description)),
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
      name: "description",
      sent_as: VariableType::Text,
      values: &[],
      about: "A line about the highlighted activity, e.g. Everyone on one team. Empty for one registered without one.",
    },
  ],
};

#[cfg(test)]
mod tests {
  use frontbox_scene::SceneSystem;

  use super::*;
  use crate::Activity;

  const STANDARD: Activity = Activity::Game("Standard");
  const JUKEBOX: Activity = Activity::Entertainment("Jukebox");

  fn menu(highlighted: Option<Activity>) -> ActivityMenu {
    ActivityMenu {
      activities: vec![STANDARD, JUKEBOX],
      highlighted,
      descriptions: [(JUKEBOX.name(), "Play any track")].into(),
    }
  }

  fn changed(to: ActivityMenu) -> StateChanged<ActivityMenu> {
    StateChanged {
      from: menu(None),
      to,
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
    assert!(!dmd.carousel.is_shown());

    dmd.on_event(&changed(menu(Some(JUKEBOX))), &context.sys_ctx());
    assert!(dmd.carousel.is_shown());
    assert_eq!(
      dmd.shown,
      Some((
        1,
        vec![
          ("name".to_string(), Value::from("Jukebox")),
          ("description".to_string(), Value::from("Play any track")),
        ]
      ))
    );

    // one registered without a description has an empty line
    dmd.on_event(&changed(menu(Some(STANDARD))), &context.sys_ctx());
    assert_eq!(
      dmd.shown,
      Some((
        0,
        vec![
          ("name".to_string(), Value::from("Standard")),
          ("description".to_string(), Value::from("")),
        ]
      ))
    );

    dmd.on_event(&changed(menu(None)), &context.sys_ctx());
    assert!(!dmd.carousel.is_shown());
    assert_eq!(dmd.shown, None);
  }

  #[test]
  fn the_next_activity_comes_from_the_right_and_the_one_before_from_the_left() {
    assert_eq!(turned_from(0, 1, 3), Side::Right);
    assert_eq!(turned_from(2, 0, 3), Side::Right);
    assert_eq!(turned_from(1, 0, 3), Side::Left);
    assert_eq!(turned_from(0, 2, 3), Side::Left);
  }
}
