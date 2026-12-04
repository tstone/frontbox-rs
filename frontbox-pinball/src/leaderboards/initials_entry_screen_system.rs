use frontbox_core::prelude::*;
use frontbox_display::prelude::*;

use crate::scenes::open_scene;
use crate::{InitialsEntry, InitialsEntryView};

const INITIALS_ENTRY_SCENE: &str = "frontbox/128x32/initials_entry.scene";
/// How long each thing the player made is named, when they made more than one
const TITLE_TIME: Duration = Duration::from_secs(2);

/// Shows initials being entered: `frontbox/128x32/initials_entry.scene` unless [`scene`](Self::scene) names another,
/// with the player, what they made (each in turn, when it's more than one), and their initials so far. It only draws:
/// `LeaderboardsSystem` takes the initials, and this shows the [`InitialsEntry`] state it publishes. The scene names
/// the display it's drawn on. A game replaces it by putting its own file under the same name in its content folder, or
/// by naming another scene.
///
/// ```rust,ignore
/// app.system(InitialsEntryScreenSystem::new().z(10));
/// ```
pub struct InitialsEntryScreenSystem {
  scene: &'static str,
  z: i8,
  player: Option<ScenePlayer>,
  /// The entry shown, from the last `InitialsEntry`
  entry: Option<InitialsEntryView>,
  /// The variables last sent, so they're only sent again when they change
  sent: Vec<(String, Value)>,
  /// Whose initials are shown, from 0, and for how long they have been
  showing: Option<(u8, Duration)>,
}

impl InitialsEntryScreenSystem {
  pub fn new() -> Self {
    Self {
      scene: INITIALS_ENTRY_SCENE,
      z: 0,
      player: None,
      entry: None,
      sent: Vec::new(),
      showing: None,
    }
  }

  /// The scene for the entry, by name, in place of the bundled one. It's sent the same variables.
  pub fn scene(mut self, name: &'static str) -> Self {
    self.scene = name;
    self
  }

  /// Draws the entry at `z` among everything on the display, which wants to be above the points. 0 unless this says
  /// otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Shows the entry, `delta` on from when it was last drawn, or nothing while there isn't one
  fn draw(&mut self, delta: Duration, ctx: &SystemContext) {
    let Some(scene) = &mut self.player else {
      return;
    };
    let Some(entry) = &self.entry else {
      if self.showing.take().is_some() {
        scene.stop(ctx);
        self.sent.clear();
      }
      return;
    };

    let shown_for = match self.showing {
      Some((player, shown_for)) if player == entry.player => shown_for + delta,
      _ => Duration::ZERO,
    };
    self.showing = Some((entry.player, shown_for));

    let variables = entry_variables(entry, shown_for);
    if variables != self.sent {
      for (name, value) in &variables {
        scene.set_variable(name.clone(), value.clone(), ctx);
      }
      self.sent = variables;
    }
    scene.start(ctx);
  }
}

impl Default for InitialsEntryScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for InitialsEntryScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows a player's initials as they enter them for the leaderboards")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.player = open_scene(&ctx.resources, self.scene, ENTRY_SENDS, self.z)
      .map(|scene| ScenePlayer::new(PlayableScene::new(scene)));
    self.entry = ctx.states.get::<InitialsEntry>().0;
    self.draw(Duration::ZERO, ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<StateChanged<InitialsEntry>>() {
      self.entry = changed.to.0.clone();
      self.draw(Duration::ZERO, ctx);
    }
  }

  /// What the player made takes turns being named
  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    self.draw(delta, ctx);
  }
}

/// What the entry scene is sent for `entry`, which has been showing for `shown_for`
fn entry_variables(entry: &InitialsEntryView, shown_for: Duration) -> Vec<(String, Value)> {
  let titles = &entry.titles;
  let title = if titles.is_empty() {
    String::new()
  } else {
    let at = (shown_for.as_millis() / TITLE_TIME.as_millis()) as usize % titles.len();
    titles[at].clone()
  };

  let mut variables = vec![
    (
      "player".to_string(),
      Value::from(format!("Player {}", entry.player + 1)),
    ),
    ("title".to_string(), Value::from(title)),
  ];
  for (at, letter) in entry.letters.into_iter().enumerate() {
    let n = at + 1;
    let letter = letter.map(String::from).unwrap_or_default();
    variables.push((format!("letter_{n}"), Value::from(letter)));
    variables.push((
      format!("letter_{n}_current"),
      Value::Bool(at == entry.cursor),
    ));
  }
  variables
}

const ENTRY_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "player",
      sent_as: VariableType::Text,
      values: &[],
      about: "Whose initials these are, e.g. Player 1",
    },
    SentVariable {
      name: "title",
      sent_as: VariableType::Text,
      values: &[],
      about: "What the player made, e.g. Grand Champion. Each in turn, when it's more than one",
    },
    SentVariable {
      name: "letter_1",
      sent_as: VariableType::Text,
      values: &[],
      about: "The first initial. `<` when the player is choosing to go back",
    },
    SentVariable {
      name: "letter_2",
      sent_as: VariableType::Text,
      values: &[],
      about: "The second initial, empty until it's reached",
    },
    SentVariable {
      name: "letter_3",
      sent_as: VariableType::Text,
      values: &[],
      about: "The third initial, empty until it's reached",
    },
    SentVariable {
      name: "letter_1_current",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether the first initial is the one being chosen",
    },
    SentVariable {
      name: "letter_2_current",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether the second initial is the one being chosen",
    },
    SentVariable {
      name: "letter_3_current",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether the third initial is the one being chosen",
    },
  ],
};

#[cfg(test)]
mod tests {
  use std::sync::LazyLock;

  use frontbox_scene::SceneSystem;

  use super::*;
  use crate::{GameEndReason, GameEnding, Leaderboard, LeaderboardsSystem};

  static SCORES: LazyLock<Leaderboard<u64>> = LazyLock::new(|| {
    Leaderboard::highest("High Scores", 2)
      .key("entry_scores")
      .rank_titles(["Grand Champion"])
  });
  static LOOPS: LazyLock<Leaderboard<u32>> =
    LazyLock::new(|| Leaderboard::highest("Loop Champion", 1).key("entry_loops"));

  fn text<'a>(variables: &'a [(String, Value)], name: &str) -> &'a Value {
    &variables.iter().find(|(n, _)| n == name).unwrap().1
  }

  #[test]
  fn the_bundled_scene_fits_what_is_sent() {
    let resources = crate::scenes::bundle();
    assert_eq!(
      ENTRY_SENDS.check(&Scene::open(&resources, INITIALS_ENTRY_SCENE).unwrap()),
      []
    );
  }

  #[test]
  fn the_entry_is_shown_while_initials_are_being_taken() {
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    context.set_resources(crate::scenes::bundle());
    let path = std::env::temp_dir().join(format!(
      "frontbox-initials-entry-{}.toml",
      std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut leaderboards = LeaderboardsSystem::new(&path)
      .final_scores(&SCORES)
      .board(&LOOPS)
      .initials_entry(
        SwitchQ::name("left"),
        SwitchQ::name("right"),
        SwitchQ::name("start"),
      );
    leaderboards.submit(&LOOPS, 0, 5);
    let game = GameEnding {
      scores: vec![crate::PlayerScore {
        team: 0,
        score: 100,
      }],
      reason: GameEndReason::Completed,
    };
    let mut shown = InitialsEntryScreenSystem::new();
    shown.on_spawn(&context.sys_ctx());
    assert!(!shown.player.as_ref().unwrap().is_started());

    // a state is set by a system that's been spawned, which this stands in for
    struct Owner;
    impl System for Owner {}
    let owner = context.insert_system(Owner);
    leaderboards.on_routine(&game, &context.svc_ctx().for_system(owner));
    for changed in context.apply_states() {
      shown.on_event(changed.event.as_ref(), &context.sys_ctx());
    }
    let entry = context.sys_ctx().states.get::<InitialsEntry>().0.unwrap();
    assert!(shown.player.as_ref().unwrap().is_started());
    assert_eq!(*text(&shown.sent, "player"), Value::from("Player 1"));
    assert_eq!(*text(&shown.sent, "letter_1"), Value::from("A"));
    assert_eq!(*text(&shown.sent, "letter_1_current"), Value::Bool(true));
    assert_eq!(*text(&shown.sent, "letter_2"), Value::from(""));

    // what they made is named one after another
    let title = |after| text(&entry_variables(&entry, after), "title").clone();
    assert_eq!(title(Duration::ZERO), Value::from("Grand Champion"));
    assert_eq!(title(TITLE_TIME), Value::from("Loop Champion"));
    assert_eq!(title(TITLE_TIME * 2), Value::from("Grand Champion"));
  }
}
