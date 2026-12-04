use frontbox_core::prelude::*;
use frontbox_gfx::scene::{Prop, Transform};
use frontbox_scene::OpenError;
use frontbox_scene::prelude::*;

use crate::operator_menu::{OperatorMenu, OperatorMenuLine, OperatorMenuPage, OperatorMenuView};

/// Rows shown at once
const ROWS_SHOWN: usize = 4;
/// How far apart rows are, in pixels. A row's fragment draws the first row, and each one below it is moved down by this.
const ROW_HEIGHT: f32 = 7.0;
/// How long the highlight takes to slide to another row
const SLIDE_DURATION: Duration = Duration::from_millis(120);

/// Shows the operator menu on the DMD while it's open, as a list of rows that scrolls to keep the highlight in view.
/// It only draws: [`OperatorMenuSystem`](crate::operator_menu::OperatorMenuSystem) takes the buttons and moves through
/// the menu, and this shows the [`OperatorMenu`] state it publishes. A setting's value is read as it's drawn, and
/// drawn again when it changes (`ConfigChanged`), whether from the menu or elsewhere (the console).
///
/// It's drawn from fragments: scenes for its parts, `door_open`, `frame`, `highlight`, `heading`, `row`, `edit`,
/// `about`, and `confirm`, in `frontbox/128x32/menu/` unless [`scene_folder`](Self::scene_folder) names another. A game
/// changes how the menu looks by putting its own files under those names in its content folder.
///
/// Each part is played as a copy of its fragment, moved down to its row. The copies are drawn frame first, then the
/// highlight, then the rows from the top. The code sets their variables:
///
/// - `highlight`: `offset`, how far it's moved from the first row to the highlighted one. It slides there when the
///   highlight moves.
/// - `heading`: `text`, the section's name above its rows, or a heading among them
/// - `row`: `label`, `value`, `opens` (it opens a section, screen, or action, so it shows the arrow), `has_value`
///   (it's a setting), and `changed` (a setting that isn't at its default). Each variable whose default points at a
///   value named `highlighted_…` or `normal_…` is pointed at the one for whether the row is highlighted, so a fragment can
///   add to what highlight changes without code.
/// - `edit`: `label`, `description`, `value` (what the setting is being changed to), `changed` (that isn't its
///   default), and `default`
/// - `about`: `version`
/// - `door_open`: shown when the door opens, before select opens the menu. `volume_shown` while inc or dec has just
///   changed the volume, with `bars`, a `|` for each step of it, and `buttons_shown` otherwise.
/// - `confirm`: `label`, the action that runs if the operator presses select
///
/// ```rust,ignore
/// app.system(OperatorMenuSystem::new(&MENU));
/// app.system(DmdOperatorMenuScreenSystem::new());
/// ```
pub struct DmdOperatorMenuScreenSystem {
  /// The folder the fragments are in
  folder: String,
  /// Of every layer it draws
  z: i8,
  /// Opened when the system spawns. `None` if any of them couldn't be, and then nothing is drawn.
  fragments: Option<Fragments>,
  /// What's on the display, in the order it's drawn
  shown: Vec<ShownPart>,
  /// The view last shown, and the parts it was shown as. `None` while the menu is closed.
  last: Option<(OperatorMenuView, Vec<Part>)>,
}

impl DmdOperatorMenuScreenSystem {
  pub fn new() -> Self {
    Self {
      folder: "frontbox/128x32/menu".into(),
      z: i8::MAX,
      fragments: None,
      shown: Vec::new(),
      last: None,
    }
  }

  /// Reads the fragments from `folder` in the content folder or among the bundled scenes, by the names
  /// [`DmdOperatorMenuScreenSystem`] lists
  pub fn scene_folder(mut self, folder: impl Into<String>) -> Self {
    self.folder = folder.into();
    self
  }

  /// Draws the menu at `z` among everything on the display. It's on top of everything unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Plays `parts`, keeping the playbacks of parts that are still in the same place. With `slide`, the highlight eases
  /// to its row rather than being put there.
  fn show(&mut self, parts: &[Part], slide: bool, ctx: &SystemContext) {
    let Some(fragments) = &self.fragments else {
      return;
    };
    for (index, part) in parts.iter().enumerate() {
      let same_place = self
        .shown
        .get(index)
        .is_some_and(|shown| shown.fragment == part.fragment && shown.row == part.row);
      if !same_place {
        let scene = placed(fragments.scene(part.fragment), part.row, self.z);
        let player = ScenePlayer::started(PlayableScene::new(scene), ctx);
        let shown = ShownPart {
          fragment: part.fragment,
          row: part.row,
          player,
        };
        match self.shown.get_mut(index) {
          Some(old) => std::mem::replace(old, shown).player.stop(ctx),
          None => self.shown.push(shown),
        }
      }
      let player = &mut self.shown[index].player;
      for (name, value) in &part.variables {
        player.set_variable(name.clone(), value.clone(), ctx);
      }
      for (name, value) in &part.eased {
        if same_place && slide {
          player.ease_variable(
            name.clone(),
            value.clone(),
            SLIDE_DURATION,
            Curve::EaseOut,
            ctx,
          );
        } else {
          player.set_variable(name.clone(), value.clone(), ctx);
        }
      }
    }
    for mut gone in self.shown.drain(parts.len()..) {
      gone.player.stop(ctx);
    }
  }

  /// What `view` shows, in the order it's drawn
  fn parts(&self, view: &OperatorMenuView, ctx: &SystemContext) -> Vec<Part> {
    match (view.page, view.highlighted_row()) {
      (OperatorMenuPage::Edit, Some(MenuRow::Config(config))) => {
        let value = view.editing.unwrap_or_else(|| ctx.config.inspect(config));
        return vec![
          Part::new(Fragment::Edit, 0)
            .variable("label", config.label)
            .variable("description", config.desc)
            .variable("value", config.format(value).as_str())
            .variable("changed", !config.is_default(value))
            .variable("default", config.format(config.default).as_str()),
        ];
      }
      (OperatorMenuPage::Confirm, Some(MenuRow::Action(label, ..))) => {
        return vec![Part::new(Fragment::Confirm, 0).variable("label", *label)];
      }
      (OperatorMenuPage::DoorOpen, _) => {
        return vec![
          Part::new(Fragment::DoorOpen, 0)
            .variable("volume_shown", view.volume.is_some())
            .variable("buttons_shown", view.volume.is_none())
            .variable("bars", "|".repeat(view.volume.unwrap_or(0).into()).as_str()),
        ];
      }
      (OperatorMenuPage::About, _) => {
        return vec![Part::new(Fragment::About, 0).variable("version", env!("CARGO_PKG_VERSION"))];
      }
      _ => {}
    }

    let lines = view.lines();
    let first = view
      .highlighted
      .saturating_sub(2)
      .min(lines.len().saturating_sub(ROWS_SHOWN));
    let rows = lines.iter().enumerate().skip(first).take(ROWS_SHOWN);
    let highlight = Vec2::new(0.0, (view.highlighted - first) as f32 * ROW_HEIGHT);
    let mut parts = vec![
      Part::new(Fragment::Frame, 0),
      Part::new(Fragment::Highlight, 0).eased("offset", highlight),
    ];
    for (row, (index, line)) in rows.enumerate() {
      let part = match line {
        OperatorMenuLine::Name(name) => Part::new(Fragment::Heading, row).variable("text", *name),
        OperatorMenuLine::Row(MenuRow::Heading(text)) => {
          Part::new(Fragment::Heading, row).variable("text", text.as_str())
        }
        OperatorMenuLine::Row(MenuRow::Config(config)) => {
          let value = ctx.config.inspect(config);
          Part::new(Fragment::Row, row).row(
            config.label,
            &config.format(value),
            false,
            !config.is_default(value),
          )
        }
        OperatorMenuLine::Row(MenuRow::Section(section)) => {
          Part::new(Fragment::Row, row).row(&section.name, "", true, false)
        }
        OperatorMenuLine::Row(MenuRow::Screen(screen)) => {
          Part::new(Fragment::Row, row).row(screen.label(), "", true, false)
        }
        OperatorMenuLine::Row(MenuRow::Action(text, ..)) => {
          Part::new(Fragment::Row, row).row(text, "", true, false)
        }
      };
      let highlighted = index == view.highlighted;
      parts.push(match &self.fragments {
        Some(fragments) if part.fragment == Fragment::Row => {
          part.highlighted(&fragments.row, highlighted)
        }
        _ => part,
      });
    }
    parts
  }

  /// Shows `view`, or nothing for `None`
  fn draw(&mut self, view: Option<OperatorMenuView>, ctx: &SystemContext) {
    let Some(view) = view else {
      if self.last.take().is_some() {
        for mut gone in self.shown.drain(..) {
          gone.player.stop(ctx);
        }
      }
      return;
    };

    // a setting shown may have changed, from the menu or elsewhere (the console), so the parts are compared too
    let parts = self.parts(&view, ctx);
    if self
      .last
      .as_ref()
      .is_some_and(|(last_view, last_parts)| *last_view == view && *last_parts == parts)
    {
      return;
    }
    // the highlight moved among the rows of the same section, so it slides there. Otherwise, such as going back to a
    // section, it's put there straight away.
    let slide = self.last.as_ref().is_some_and(|(last, _)| {
      std::ptr::eq(last.section, view.section)
        && last.page == OperatorMenuPage::Lines
        && view.page == OperatorMenuPage::Lines
        && last.highlighted != view.highlighted
    });
    self.show(&parts, slide, ctx);
    self.last = Some((view, parts));
  }
}

impl Default for DmdOperatorMenuScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for DmdOperatorMenuScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows the operator menu on the DMD while it's open")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    match Fragments::open(&ctx.resources, &self.folder) {
      Ok(fragments) => self.fragments = Some(fragments),
      Err(error) => log::error!(
        target: "frontbox::display",
        "The menu can't be drawn: {error}{}",
        frontbox_display::bundle_hint(&self.folder)
      ),
    }
    self.draw(ctx.states.get::<OperatorMenu>().0, ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<OperatorMenu>>() {
      self.draw(changed.to.0, ctx);
    } else if event.is::<ConfigChanged>() {
      self.draw(ctx.states.get::<OperatorMenu>().0, ctx);
    }
  }
}

/// A copy of `scene` moved down to `row`, with every display layer at `z`. A layer without a region covers the whole
/// display, so it stays where it is.
fn placed(scene: &Scene, row: usize, z: i8) -> Scene {
  let mut scene = scene.clone();
  let offset = Vec2::new(0.0, row as f32 * ROW_HEIGHT);
  for layer in scene
    .layers
    .iter_mut()
    .filter_map(SceneLayer::as_display_mut)
  {
    layer.z = z;
    if let Some(region) = &mut layer.layer.region
      && row > 0
    {
      region
        .transform
        .push(Transform::Translate(Prop::Fixed(offset)));
    }
  }
  scene
}

/// The menu's fragments, opened from the content folder or the bundled scenes
struct Fragments {
  door_open: Scene,
  frame: Scene,
  highlight: Scene,
  heading: Scene,
  row: Scene,
  edit: Scene,
  about: Scene,
  confirm: Scene,
}

impl Fragments {
  fn open(resources: &Resources, folder: &str) -> Result<Self, OpenError> {
    let open = |name: &str, sends: Sends| {
      let path = format!("{folder}/{name}.scene");
      let scene = Scene::open(resources, &path)?;
      sends.log_mismatches(&path, &scene);
      Ok(scene)
    };
    Ok(Self {
      door_open: open("door_open", DOOR_OPEN_SENDS)?,
      frame: open("frame", Sends { variables: &[] })?,
      highlight: open("highlight", HIGHLIGHT_SENDS)?,
      heading: open("heading", HEADING_SENDS)?,
      row: open("row", ROW_SENDS)?,
      edit: open("edit", EDIT_SENDS)?,
      about: open("about", ABOUT_SENDS)?,
      confirm: open("confirm", CONFIRM_SENDS)?,
    })
  }

  fn scene(&self, fragment: Fragment) -> &Scene {
    match fragment {
      Fragment::DoorOpen => &self.door_open,
      Fragment::Frame => &self.frame,
      Fragment::Highlight => &self.highlight,
      Fragment::Heading => &self.heading,
      Fragment::Row => &self.row,
      Fragment::Edit => &self.edit,
      Fragment::About => &self.about,
      Fragment::Confirm => &self.confirm,
    }
  }
}

const DOOR_OPEN_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "volume_shown",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether inc or dec has just changed the volume",
    },
    SentVariable {
      name: "buttons_shown",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether the volume isn't showing, so what the buttons do can",
    },
    SentVariable {
      name: "bars",
      sent_as: VariableType::Text,
      values: &[],
      about: "A `|` for each step of the volume",
    },
  ],
};

const HIGHLIGHT_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "offset",
    sent_as: VariableType::Vec2,
    values: &[],
    about: "How far it's moved from the first row to the highlighted one",
  }],
};

const HEADING_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "text",
    sent_as: VariableType::Text,
    values: &[],
    about: "The heading",
  }],
};

const ROW_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "label",
      sent_as: VariableType::Text,
      values: &[],
      about: "What the row is",
    },
    SentVariable {
      name: "value",
      sent_as: VariableType::Text,
      values: &[],
      about: "A setting's value, or no text",
    },
    SentVariable {
      name: "opens",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether it opens a section, screen, or action",
    },
    SentVariable {
      name: "has_value",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether it's a setting",
    },
    SentVariable {
      name: "changed",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether it's a setting that isn't at its default",
    },
  ],
};

const EDIT_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "label",
      sent_as: VariableType::Text,
      values: &[],
      about: "The setting's name",
    },
    SentVariable {
      name: "description",
      sent_as: VariableType::Text,
      values: &[],
      about: "What the setting does",
    },
    SentVariable {
      name: "value",
      sent_as: VariableType::Text,
      values: &[],
      about: "The setting's value",
    },
    SentVariable {
      name: "changed",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether it isn't at its default",
    },
    SentVariable {
      name: "default",
      sent_as: VariableType::Text,
      values: &[],
      about: "The setting's default, which inc and dec pressed together put it back to",
    },
  ],
};

const ABOUT_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "version",
    sent_as: VariableType::Text,
    values: &[],
    about: "Frontbox's version",
  }],
};

const CONFIRM_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "label",
    sent_as: VariableType::Text,
    values: &[],
    about: "The action to confirm",
  }],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fragment {
  DoorOpen,
  Frame,
  Highlight,
  Heading,
  Row,
  Edit,
  About,
  Confirm,
}

/// One part of what the menu shows: a fragment on a row, and the variables to set on it
#[derive(Debug, Clone, PartialEq)]
struct Part {
  fragment: Fragment,
  row: usize,
  variables: Vec<(String, Value)>,
  /// Eased to their values when the part is already shown, rather than set
  eased: Vec<(String, Value)>,
}

impl Part {
  fn new(fragment: Fragment, row: usize) -> Self {
    Self {
      fragment,
      row,
      variables: Vec::new(),
      eased: Vec::new(),
    }
  }

  fn variable(mut self, name: &str, value: impl Into<Value>) -> Self {
    self.variables.push((name.into(), value.into()));
    self
  }

  fn eased(mut self, name: &str, value: impl Into<Value>) -> Self {
    self.eased.push((name.into(), value.into()));
    self
  }

  /// The variables of a `row` fragment
  fn row(self, label: &str, value: &str, opens: bool, changed: bool) -> Self {
    self
      .variable("label", label)
      .variable("value", value)
      .variable("opens", opens)
      .variable("has_value", !opens)
      .variable("changed", changed)
  }

  /// Points each of `scene`'s variables whose default is a `highlighted_…` or `normal_…` value at the one for `highlighted`
  fn highlighted(mut self, scene: &Scene, highlighted: bool) -> Self {
    let state = if highlighted {
      "highlighted_"
    } else {
      "normal_"
    };
    for (name, default) in &scene.variables {
      let Value::Named(value) = default else {
        continue;
      };
      if let Some(rest) = value
        .strip_prefix("highlighted_")
        .or_else(|| value.strip_prefix("normal_"))
      {
        self
          .variables
          .push((name.clone(), Value::named(format!("{state}{rest}"))));
      }
    }
    self
  }
}

/// A part on the display
struct ShownPart {
  fragment: Fragment,
  row: usize,
  player: ScenePlayer,
}

#[cfg(test)]
mod tests {
  use frontbox_scene::{PlaybackId, SceneSystem};

  use super::*;
  use crate::coin_door::{MenuButton, MenuButtonPressed};
  use crate::operator_menu::OperatorMenuSystem;

  fn root() -> MenuSection {
    MenuSection::root()
      .section(MenuSection::new("Audio"))
      .section(MenuSection::new("Lights"))
      .about()
  }

  /// The DMD, and the menu it shows
  struct Shown {
    dmd: DmdOperatorMenuScreenSystem,
    menu: SystemHandle,
  }

  /// A context with the bundled scenes and the door open for `root`, and the DMD showing the warning
  fn door_opened(context: &mut TestContext, root: MenuSection) -> Shown {
    context.insert_system(SceneSystem::new());
    context.set_resources(crate::scenes::bundle());
    let menu = context.insert_system(OperatorMenuSystem::new(Box::leak(Box::new(root))));
    let mut dmd = DmdOperatorMenuScreenSystem::new();
    dmd.on_spawn(&context.sys_ctx());
    let mut shown = Shown { dmd, menu };
    // the door opening activates the menu
    act(context, &mut shown, |menu, ctx| menu.on_reactivate(ctx));
    shown
  }

  /// [`door_opened`], with select pressed to open the menu
  fn spawned(context: &mut TestContext, root: MenuSection) -> Shown {
    let mut shown = door_opened(context, root);
    press(context, &mut shown, SELECT);
    shown
  }

  /// Has the menu do `action`, then hands the DMD the `StateChanged` events that follow, as the run loop would
  fn act(
    context: &mut TestContext,
    shown: &mut Shown,
    action: impl FnOnce(&mut OperatorMenuSystem, &SystemContext),
  ) {
    let ctx = context.svc_ctx().for_system(shown.menu);
    ctx
      .systems
      .with::<OperatorMenuSystem, _>(|menu| action(menu, &ctx));
    for changed in context.apply_states() {
      shown
        .dmd
        .on_event(changed.event.as_ref(), &context.sys_ctx());
    }
  }

  /// Presses `button` in the menu, and has the DMD show what it changed
  fn press(context: &mut TestContext, shown: &mut Shown, button: MenuButton) {
    act(context, shown, |menu, ctx| {
      menu.on_event(
        &MenuButtonPressed {
          button,
          repeated: false,
        },
        ctx,
      )
    });
  }

  const INC: MenuButton = MenuButton::Inc;
  const SELECT: MenuButton = MenuButton::Select;
  const BACK: MenuButton = MenuButton::Back;

  /// The parts last shown
  fn parts(shown: &Shown) -> Vec<Part> {
    shown
      .dmd
      .last
      .as_ref()
      .map(|(_, parts)| parts.clone())
      .unwrap_or_default()
  }

  fn shown(context: &TestContext) -> Vec<PlaybackId> {
    let ctx = context.sys_ctx();
    let scenes = ctx.systems.get::<SceneSystem>().unwrap();
    scenes.shown().map(|(id, _)| id).collect()
  }

  fn variable<'a>(part: &'a Part, name: &str) -> Option<&'a Value> {
    part
      .variables
      .iter()
      .find(|(variable, _)| variable == name)
      .map(|(_, value)| value)
  }

  fn advance(context: &TestContext, ms: u64) {
    let ctx = context.sys_ctx();
    ctx
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.on_tick(Duration::from_millis(ms), &ctx));
  }

  /// The highlight's offset as it's drawn now
  fn offset(context: &TestContext) -> Option<Value> {
    let ctx = context.sys_ctx();
    let scenes = ctx.systems.get::<SceneSystem>().unwrap();
    let (_, highlight) = scenes.shown().nth(1).unwrap();
    highlight.moment().variables.get("offset").cloned()
  }

  #[test]
  fn opening_the_door_shows_only_the_warning() {
    let mut context = TestContext::default();
    let dmd = door_opened(&mut context, root());
    let fragments: Vec<_> = parts(&dmd).iter().map(|part| part.fragment).collect();
    assert_eq!(fragments, [Fragment::DoorOpen]);
    assert_eq!(shown(&context).len(), 1);
  }

  #[test]
  fn the_menu_is_its_frame_then_a_part_for_each_row() {
    let mut context = TestContext::default();
    let dmd = spawned(&mut context, root());
    let parts = parts(&dmd);
    let fragments: Vec<_> = parts.iter().map(|part| (part.fragment, part.row)).collect();
    assert_eq!(
      fragments,
      [
        (Fragment::Frame, 0),
        (Fragment::Highlight, 0),
        (Fragment::Heading, 0),
        (Fragment::Row, 1),
        (Fragment::Row, 2),
        (Fragment::Row, 3)
      ]
    );
    assert_eq!(variable(&parts[2], "text"), Some(&Value::from("Frontbox")));
    assert_eq!(variable(&parts[3], "label"), Some(&Value::from("Audio")));
    assert_eq!(variable(&parts[3], "opens"), Some(&Value::from(true)));
    assert_eq!(shown(&context).len(), 6);
  }

  #[test]
  fn nothing_is_shown_while_the_menu_is_closed() {
    let mut context = TestContext::default();
    let mut dmd = spawned(&mut context, root());
    // the door closing deactivates the menu
    act(&mut context, &mut dmd, |menu, ctx| menu.on_deactivate(ctx));
    assert_eq!(shown(&context), []);
  }

  #[test]
  fn the_highlighted_row_points_its_variables_at_the_highlighted_values() {
    let mut context = TestContext::default();
    let dmd = spawned(&mut context, root());
    let parts = parts(&dmd);
    assert_eq!(
      variable(&parts[3], "text_color"),
      Some(&Value::named("highlighted_text_color"))
    );
    assert_eq!(
      variable(&parts[4], "text_color"),
      Some(&Value::named("normal_text_color"))
    );
  }

  #[test]
  fn moving_the_highlight_keeps_the_playbacks_of_parts_in_the_same_place() {
    let mut context = TestContext::default();
    let mut dmd = spawned(&mut context, root());
    let before = shown(&context);
    press(&mut context, &mut dmd, INC);
    assert_eq!(shown(&context), before);
    assert_eq!(
      variable(&parts(&dmd)[4], "text_color"),
      Some(&Value::named("highlighted_text_color"))
    );
  }

  #[test]
  fn the_highlight_slides_to_the_highlighted_row() {
    let mut context = TestContext::default();
    let mut dmd = spawned(&mut context, root());
    press(&mut context, &mut dmd, INC);
    // it starts on the first row that can be highlighted, below the heading
    advance(&context, 60);
    let Some(Value::Vec2(halfway)) = offset(&context) else {
      panic!("no offset");
    };
    assert!(halfway.y > 7.0 && halfway.y < 14.0, "{halfway}");
    advance(&context, 100);
    assert_eq!(offset(&context), Some(Value::Vec2(Vec2::new(0.0, 14.0))));
  }

  #[test]
  fn going_back_puts_the_highlight_on_its_row_without_sliding() {
    let mut context = TestContext::default();
    let mut dmd = spawned(&mut context, root());
    press(&mut context, &mut dmd, INC);
    press(&mut context, &mut dmd, SELECT);
    advance(&context, 200);
    press(&mut context, &mut dmd, BACK);
    advance(&context, 1);
    assert_eq!(offset(&context), Some(Value::Vec2(Vec2::new(0.0, 14.0))));
  }

  #[test]
  fn a_setting_changed_elsewhere_is_shown() {
    static SPEED: std::sync::LazyLock<Config<u8>> = std::sync::LazyLock::new(|| {
      Config::new("Speed", "How fast", 1, Ranges::u8(1, 5)).key("menu_test_speed")
    });
    let mut context = TestContext::default();
    let mut dmd = spawned(
      &mut context,
      MenuSection::root().configs(vec![SPEED.display()]),
    );

    context.sys_ctx().config.set(&SPEED, 4);
    // nothing in the menu changed, but `ConfigChanged` says a setting it shows did
    for event in context.events_emitted() {
      dmd.dmd.on_event(event.event.as_ref(), &context.sys_ctx());
    }
    let parts = parts(&dmd);
    assert_eq!(variable(&parts[3], "value"), Some(&Value::from("4")));
    assert_eq!(variable(&parts[3], "changed"), Some(&Value::from(true)));
  }

  #[test]
  fn a_screen_of_its_own_takes_the_place_of_the_rows() {
    let mut context = TestContext::default();
    let mut dmd = spawned(&mut context, root());
    // About is last, after the two sections
    press(&mut context, &mut dmd, INC);
    press(&mut context, &mut dmd, INC);
    press(&mut context, &mut dmd, SELECT);
    let parts = parts(&dmd);
    assert_eq!(
      parts.iter().map(|part| part.fragment).collect::<Vec<_>>(),
      [Fragment::About]
    );
    assert_eq!(shown(&context).len(), 1);
  }

  #[test]
  fn the_bundled_fragments_fit_what_the_menu_sends() {
    let fragments = Fragments::open(&crate::scenes::bundle(), "frontbox/128x32/menu").unwrap();
    for (scene, sends) in [
      (&fragments.door_open, DOOR_OPEN_SENDS),
      (&fragments.highlight, HIGHLIGHT_SENDS),
      (&fragments.heading, HEADING_SENDS),
      (&fragments.row, ROW_SENDS),
      (&fragments.edit, EDIT_SENDS),
      (&fragments.about, ABOUT_SENDS),
      (&fragments.confirm, CONFIRM_SENDS),
    ] {
      assert_eq!(sends.check(scene), []);
    }
  }

  #[test]
  fn a_copy_is_moved_down_to_its_row_and_drawn_at_the_menus_z() {
    let fragments = Fragments::open(&crate::scenes::bundle(), "frontbox/128x32/menu").unwrap();
    let copy = placed(&fragments.row, 2, 5);
    let layer = copy.layers[0].as_display().unwrap();
    assert_eq!(layer.z, 5);
    let translate = layer
      .layer
      .region
      .as_ref()
      .unwrap()
      .transform
      .last()
      .unwrap();
    assert!(
      matches!(translate, Transform::Translate(Prop::Fixed(offset)) if *offset == Vec2::new(0.0, 14.0))
    );
  }
}
