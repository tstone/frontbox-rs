//! Drawing a screen on the DMD from fragments: scenes for its parts, each played as a copy moved down to its row. Shared
//! by the operator menu's screen and the screens of the tools it starts, so their lists look the same.

use frontbox_core::prelude::*;
use frontbox_gfx::scene::{Prop, Transform};
use frontbox_scene::prelude::*;

/// Rows shown at once
pub(crate) const ROWS_SHOWN: usize = 4;
/// How far apart rows are, in pixels. A row's fragment draws the first row, and each one below it is moved down by this.
pub(crate) const ROW_HEIGHT: f32 = 7.0;
/// How long the highlight takes to slide to another row
const SLIDE_DURATION: Duration = Duration::from_millis(120);

/// The parts on the display, in the order they're drawn
pub(crate) struct ShownParts<F> {
  shown: Vec<ShownPart<F>>,
}

impl<F: Copy + PartialEq> ShownParts<F> {
  pub(crate) fn new() -> Self {
    Self { shown: Vec::new() }
  }

  /// Plays `parts`, each a copy of the scene `scene` gives for its fragment, keeping the playbacks of parts that are
  /// still in the same place. With `slide`, eased variables ease to their values rather than being set.
  pub(crate) fn show<'s>(
    &mut self,
    parts: &[Part<F>],
    slide: bool,
    z: i8,
    scene: impl Fn(F) -> &'s Scene,
    ctx: &SystemContext,
  ) {
    for (index, part) in parts.iter().enumerate() {
      let same_place = self
        .shown
        .get(index)
        .is_some_and(|shown| shown.fragment == part.fragment && shown.row == part.row);
      if !same_place {
        let copy = placed(scene(part.fragment), part.row, z);
        let player = ScenePlayer::started(PlayableScene::new(copy), ctx);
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

  /// Stops every part
  pub(crate) fn clear(&mut self, ctx: &SystemContext) {
    for mut gone in self.shown.drain(..) {
      gone.player.stop(ctx);
    }
  }
}

/// One part of a screen: a fragment on a row, and the variables to set on it
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Part<F> {
  pub(crate) fragment: F,
  pub(crate) row: usize,
  pub(crate) variables: Vec<(String, Value)>,
  /// Eased to their values when the part is already shown, rather than set
  pub(crate) eased: Vec<(String, Value)>,
}

impl<F> Part<F> {
  pub(crate) fn new(fragment: F, row: usize) -> Self {
    Self {
      fragment,
      row,
      variables: Vec::new(),
      eased: Vec::new(),
    }
  }

  pub(crate) fn variable(mut self, name: &str, value: impl Into<Value>) -> Self {
    self.variables.push((name.into(), value.into()));
    self
  }

  pub(crate) fn eased(mut self, name: &str, value: impl Into<Value>) -> Self {
    self.eased.push((name.into(), value.into()));
    self
  }

  /// The variables of a `row` fragment
  pub(crate) fn row(self, label: &str, value: &str, opens: bool, changed: bool) -> Self {
    self
      .variable("label", label)
      .variable("value", value)
      .variable("opens", opens)
      .variable("has_value", !opens)
      .variable("changed", changed)
  }

  /// Points each of `scene`'s variables whose default is a `highlighted_…` or `normal_…` value at the one for `highlighted`
  pub(crate) fn highlighted(mut self, scene: &Scene, highlighted: bool) -> Self {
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

/// The first of `lines` shown, so the highlighted one stays in view with two above it where it can
pub(crate) fn first_row_shown(highlighted: usize, lines: usize) -> usize {
  highlighted
    .saturating_sub(2)
    .min(lines.saturating_sub(ROWS_SHOWN))
}

/// A copy of `scene` moved down to `row`, with every display layer at `z`. A layer without a region covers the whole
/// display, so it stays where it is.
pub(crate) fn placed(scene: &Scene, row: usize, z: i8) -> Scene {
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

/// A part on the display
struct ShownPart<F> {
  fragment: F,
  row: usize,
  player: ScenePlayer,
}

pub(crate) const HIGHLIGHT_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "offset",
    sent_as: VariableType::Vec2,
    values: &[],
    about: "How far it's moved from the first row to the highlighted one",
  }],
};

pub(crate) const HEADING_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "text",
    sent_as: VariableType::Text,
    values: &[],
    about: "The heading",
  }],
};

pub(crate) const ROW_SENDS: Sends = Sends {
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

pub(crate) const CONFIRM_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "label",
    sent_as: VariableType::Text,
    values: &[],
    about: "The action to confirm",
  }],
};
