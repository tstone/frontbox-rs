use frontbox_core::prelude::*;
use frontbox_display::prelude::*;

use crate::scenes::open_scene;
use crate::{GamePhase, GameSession, Scores};

const POINTS_SCENE: &str = "frontbox/128x32/points.scene";
const TRANSITION_SCENE: &str = "frontbox/128x32/player_transition.scene";
/// Players the points scene has a score for
const PLAYERS: u8 = 4;

/// Shows the game's points while a game is running: `frontbox/128x32/points.scene` unless
/// [`points_scene`](Self::points_scene) names another, with each player's score, the current player, and their ball.
/// When the turn passes to another player, `frontbox/128x32/player_transition.scene` (or
/// [`transition_scene`](Self::transition_scene)) plays once beneath it, centered on that player's score. The scenes name
/// the displays they're drawn on. A game replaces either by putting its own file under the same name in its content
/// folder, or by naming another scene.
///
/// It only draws: it shows the [`GameSession`] state the game manager publishes, with each team's score from the
/// [`Scores`] state `ScoreSystem` publishes.
///
/// ```rust,ignore
/// app.system(PointsScreenSystem::new());
/// ```
pub struct PointsScreenSystem {
  points_scene: &'static str,
  transition_scene: &'static str,
  z: i8,
  points: Option<ScenePlayer>,
  transition: Option<ScenePlayer>,
  /// The variables last sent, so they're only sent again when they change
  sent: Vec<(String, Value)>,
  /// The current player when the points were last sent, from 0. `None` before a game's first.
  player: Option<u8>,
}

impl PointsScreenSystem {
  pub fn new() -> Self {
    Self {
      points_scene: POINTS_SCENE,
      transition_scene: TRANSITION_SCENE,
      z: 0,
      points: None,
      transition: None,
      sent: Vec::new(),
      player: None,
    }
  }

  /// The scene for the points, by name, in place of the bundled one. It's sent the same variables.
  pub fn points_scene(mut self, name: &'static str) -> Self {
    self.points_scene = name;
    self
  }

  /// The scene played when the turn passes to another player, by name, in place of the bundled one. It's sent the same
  /// variables.
  pub fn transition_scene(mut self, name: &'static str) -> Self {
    self.transition_scene = name;
    self
  }

  /// Draws the points at `z` among everything on the display, and the transition just beneath them. 0 unless this says
  /// otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Shows the points as the game session and scores stand, and the transition if another player is up
  fn draw(&mut self, ctx: &SystemContext) {
    let session = ctx.states.get::<GameSession>();
    let Scores(scores) = ctx.states.get::<Scores>();
    let player = session.current_player();
    let variables = points_variables(&session, &scores);

    if self.player.is_some_and(|last| last != player)
      && let Some(transition) = &mut self.transition
    {
      transition.set_variable(
        "center",
        Value::named(format!("player_{}", player + 1)),
        ctx,
      );
      transition.restart(ctx);
    }
    self.player = Some(player);

    let Some(points) = &mut self.points else {
      return;
    };
    if variables != self.sent {
      for (name, value) in &variables {
        points.set_variable(name.clone(), value.clone(), ctx);
      }
      self.sent = variables;
    }
    points.start(ctx);
  }
}

impl Default for PointsScreenSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for PointsScreenSystem {
  fn description() -> Option<&'static str> {
    Some("Shows each player's score and ball during a game")
  }

  /// Not while the game is paused, when the display is the operator menu's
  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx
      .states
      .is_any(&[GamePhase::Starting, GamePhase::Active, GamePhase::Ending])
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    let open = |name, sends, z| {
      open_scene(&ctx.resources, name, sends, z)
        .map(|scene| ScenePlayer::new(PlayableScene::new(scene)))
    };
    self.points = open(self.points_scene, POINTS_SENDS, self.z);
    self.transition = open(
      self.transition_scene,
      TRANSITION_SENDS,
      self.z.saturating_sub(1),
    );
    // spawned with a game already running
    if self.is_active(ctx) {
      self.draw(ctx);
    }
  }

  /// A new game starts with no transition, and its points all sent afresh. So does a game picking up after a pause.
  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.sent.clear();
    self.player = None;
    self.draw(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<StateChanged<GameSession>>() || event.is::<StateChanged<Scores>>() {
      self.draw(ctx);
    }
  }
}

/// What the points scene is sent for `state`, with each team's score in `team_scores`. The scores along the bottom
/// are only shown with more than one player.
fn points_variables(state: &GameSession, team_scores: &[u64]) -> Vec<(String, Value)> {
  let (count, current) = (state.player_count(), state.current_player());
  // a player's score is their team's
  let score = |player| {
    state
      .player(player)
      .and_then(|player| team_scores.get(player.team as usize))
      .map_or(0, |score| *score as i64)
  };
  let mut variables = vec![
    ("score".to_string(), Value::Int(score(current))),
    ("player".to_string(), Value::Int(current as i64 + 1)),
    (
      "ball".to_string(),
      Value::Int(state.current_player_turn() as i64 + 1),
    ),
  ];
  for player in 0..PLAYERS {
    let n = player + 1;
    let color = if player == current {
      "current"
    } else {
      "waiting"
    };
    variables.push((format!("score_{n}"), Value::Int(score(player))));
    variables.push((format!("player_{n}_color"), Value::named(color)));
    variables.push((
      format!("player_{n}_visible"),
      Value::Bool(count > 1 && player < count),
    ));
  }
  variables
}

const POINTS_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "score",
      sent_as: VariableType::Number,
      values: &[],
      about: "The current player's score",
    },
    SentVariable {
      name: "player",
      sent_as: VariableType::Number,
      values: &[],
      about: "The current player, from 1",
    },
    SentVariable {
      name: "ball",
      sent_as: VariableType::Number,
      values: &[],
      about: "The current player's ball, from 1",
    },
    SentVariable {
      name: "score_1",
      sent_as: VariableType::Number,
      values: &[],
      about: "Player 1's score",
    },
    SentVariable {
      name: "score_2",
      sent_as: VariableType::Number,
      values: &[],
      about: "Player 2's score",
    },
    SentVariable {
      name: "score_3",
      sent_as: VariableType::Number,
      values: &[],
      about: "Player 3's score",
    },
    SentVariable {
      name: "score_4",
      sent_as: VariableType::Number,
      values: &[],
      about: "Player 4's score",
    },
    SentVariable {
      name: "player_1_color",
      sent_as: VariableType::Color,
      values: &["current", "waiting"],
      about: "Player 1's score's color",
    },
    SentVariable {
      name: "player_2_color",
      sent_as: VariableType::Color,
      values: &["current", "waiting"],
      about: "Player 2's score's color",
    },
    SentVariable {
      name: "player_3_color",
      sent_as: VariableType::Color,
      values: &["current", "waiting"],
      about: "Player 3's score's color",
    },
    SentVariable {
      name: "player_4_color",
      sent_as: VariableType::Color,
      values: &["current", "waiting"],
      about: "Player 4's score's color",
    },
    SentVariable {
      name: "player_1_visible",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether player 1's score is shown",
    },
    SentVariable {
      name: "player_2_visible",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether player 2's score is shown",
    },
    SentVariable {
      name: "player_3_visible",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether player 3's score is shown",
    },
    SentVariable {
      name: "player_4_visible",
      sent_as: VariableType::Bool,
      values: &[],
      about: "Whether player 4's score is shown",
    },
  ],
};

const TRANSITION_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "center",
    sent_as: VariableType::Vec2,
    values: &["player_1", "player_2", "player_3", "player_4"],
    about: "Where the player whose turn it is now has their score",
  }],
};

#[cfg(test)]
mod tests {
  use super::*;

  fn variable<'a>(variables: &'a [(String, Value)], name: &str) -> &'a Value {
    &variables
      .iter()
      .find(|(variable, _)| variable == name)
      .unwrap()
      .1
  }

  fn game(players: u8) -> GameSession {
    let mut state = GameSession::new(4, crate::TeamLayout::Separate);
    (0..players).for_each(|_| {
      state.add_player();
    });
    state
  }

  /// Stands in for the game manager and `ScoreSystem`, which set the states
  struct Owner;
  impl System for Owner {}

  /// Sets `session` and `scores` as `owner`, and hands the points the `StateChanged` events, as the run loop would
  fn publish(
    context: &mut TestContext,
    points: &mut PointsScreenSystem,
    owner: SystemHandle,
    session: &GameSession,
    scores: &[u64],
  ) {
    let ctx = context.svc_ctx().for_system(owner);
    ctx.states.set(session.clone());
    ctx.states.set(Scores(scores.to_vec()));
    for changed in context.apply_states() {
      points.on_event(changed.event.as_ref(), &context.sys_ctx());
    }
  }

  #[test]
  fn the_points_are_drawn_as_the_session_and_scores_change() {
    let mut context = TestContext::default();
    context.insert_system(frontbox_scene::SceneSystem::new());
    context.set_resources(crate::scenes::bundle());
    let owner = context.insert_system(Owner);
    let mut points = PointsScreenSystem::new();
    points.on_spawn(&context.sys_ctx());

    let mut session = game(2);
    publish(&mut context, &mut points, owner, &session, &[100, 250]);
    assert!(points.points.as_ref().unwrap().is_started());
    assert_eq!(variable(&points.sent, "score"), &Value::Int(100));
    assert!(!points.transition.as_ref().unwrap().is_started());

    // player 2 is up
    session.advance_turn();
    publish(&mut context, &mut points, owner, &session, &[100, 250]);
    assert_eq!(variable(&points.sent, "player"), &Value::Int(2));
    assert_eq!(variable(&points.sent, "score"), &Value::Int(250));
    assert!(points.transition.as_ref().unwrap().is_started());
  }

  #[test]
  fn the_current_player_is_counted_from_1_and_their_score_is_in_current() {
    let mut state = game(2);
    state.advance_turn();
    let variables = points_variables(&state, &[100, 250]);
    assert_eq!(variable(&variables, "player"), &Value::Int(2));
    assert_eq!(variable(&variables, "score"), &Value::Int(250));
    assert_eq!(variable(&variables, "score_1"), &Value::Int(100));
    assert_eq!(variable(&variables, "ball"), &Value::Int(1));
    assert_eq!(
      variable(&variables, "player_2_color"),
      &Value::named("current")
    );
    assert_eq!(
      variable(&variables, "player_1_color"),
      &Value::named("waiting")
    );
  }

  #[test]
  fn the_scores_along_the_bottom_are_for_the_players_in_a_game_of_more_than_one() {
    let alone = points_variables(&game(1), &[0]);
    assert_eq!(variable(&alone, "player_1_visible"), &Value::Bool(false));
    let two = points_variables(&game(2), &[0, 0]);
    assert_eq!(variable(&two, "player_2_visible"), &Value::Bool(true));
    assert_eq!(variable(&two, "player_3_visible"), &Value::Bool(false));
  }

  #[test]
  fn the_bundled_scenes_fit_what_is_sent() {
    let resources = crate::scenes::bundle();
    for (name, sends) in [
      (POINTS_SCENE, POINTS_SENDS),
      (TRANSITION_SCENE, TRANSITION_SENDS),
    ] {
      assert_eq!(
        sends.check(&Scene::open(&resources, name).unwrap()),
        [],
        "{name}"
      );
    }
  }
}
