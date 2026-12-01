use frontbox_core::prelude::*;
use frontbox_display::prelude::*;

use crate::scenes::open_scene;
use crate::{
  GameEnding, GamePhase, LeaderboardsSystem, MachineActivity, PlayerEntry, TEAM_TITLE_PREFIX,
};

const LAST_SCORE_SCENE: &str = "frontbox/128x32/attract/last_score.scene";
const LEADERBOARD_SCENE: &str = "frontbox/128x32/attract/leaderboard.scene";
const PRESS_START_SCENE: &str = "frontbox/128x32/attract/press_start.scene";

/// Attract mode: while no game is running, plays a list of screens, each a scene on whatever displays and lights it
/// names, one after another, and starts over at the end of the list. Each screen plays until its scene completes, so a
/// scene that never completes (static, or repeating forever) stays up until a button steps past it. The
/// [`flippers`](Self::flippers) step back and forward through the screens. When a game ends, it goes to the first of
/// the last game's scores. `Leaderboards` is a screen for each entry on each leaderboard, one after another.
///
/// ```rust,ignore
/// app.system(
///   AttractSystem::new(vec![
///     AttractScreen::Scene("dmd/title.scene"),
///     AttractScreen::LastScore(0),
///     AttractScreen::PressStart,
///     AttractScreen::LastScore(1),
///     AttractScreen::Leaderboards,
///   ])
///   .flippers(&cabinet::LEFT_FLIPPER, &cabinet::RIGHT_FLIPPER),
/// );
/// ```
pub struct AttractSystem {
  screens: Vec<AttractScreen>,
  /// Each screen's scene, opened when the system spawns. `None` for one that couldn't be, which is skipped.
  scenes: Vec<Option<Scene>>,
  /// The switches that step back and forward through the screens
  flippers: Option<(SwitchQ, SwitchQ)>,
  last_score_scene: &'static str,
  leaderboard_scene: &'static str,
  press_start_scene: &'static str,
  z: i8,
  /// The screen that's shown, or is shown next if none is
  current: usize,
  /// Which of the current screen's pages is shown. Only `Leaderboards` has more than one.
  page: usize,
  player: Option<ScenePlayer>,
  last_scores: Vec<u64>,
}

impl AttractSystem {
  pub fn new(screens: Vec<AttractScreen>) -> Self {
    Self {
      screens,
      scenes: Vec::new(),
      flippers: None,
      last_score_scene: LAST_SCORE_SCENE,
      leaderboard_scene: LEADERBOARD_SCENE,
      press_start_scene: PRESS_START_SCENE,
      z: 0,
      current: 0,
      page: 0,
      player: None,
      last_scores: Vec::new(),
    }
  }

  /// The switches that step back (`previous`) and forward (`next`) through the screens, such as the flipper buttons.
  /// Without them, the screens only move on as each completes.
  pub fn flippers(mut self, previous: impl Into<SwitchQ>, next: impl Into<SwitchQ>) -> Self {
    self.flippers = Some((previous.into(), next.into()));
    self
  }

  /// The scene for `AttractScreen::LastScore`, by name, in place of the bundled one. It's sent the same variables.
  pub fn last_score_scene(mut self, name: &'static str) -> Self {
    self.last_score_scene = name;
    self
  }

  /// The scene for `AttractScreen::Leaderboards`, by name, in place of the bundled one. It's sent the same variables.
  pub fn leaderboard_scene(mut self, name: &'static str) -> Self {
    self.leaderboard_scene = name;
    self
  }

  /// The scene for `AttractScreen::PressStart`, by name, in place of the bundled one
  pub fn press_start_scene(mut self, name: &'static str) -> Self {
    self.press_start_scene = name;
    self
  }

  /// Draws the screens' display layers at `z` among everything on the display. 0 unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// Whether screen `index` has something to show now
  fn can_show(&self, index: usize, ctx: &SystemContext) -> bool {
    if self.scenes.get(index).is_none_or(Option::is_none) {
      return false;
    }
    match self.screens[index] {
      AttractScreen::Scene(_) => true,
      AttractScreen::LastScore(player) => player < self.last_scores.len(),
      AttractScreen::PressStart => ctx.states.is(PlayerEntry::Open),
      AttractScreen::Leaderboards => !leaderboard_pages(ctx).is_empty(),
    }
  }

  /// How many pages screen `index` has now
  fn pages_of(&self, index: usize, ctx: &SystemContext) -> usize {
    match self.screens[index] {
      AttractScreen::Leaderboards => leaderboard_pages(ctx).len(),
      _ => 1,
    }
  }

  /// The first screen from `index` on, going by `step`, that has something to show. `None` if none does.
  fn showable_from(&self, index: usize, step: isize, ctx: &SystemContext) -> Option<usize> {
    let count = self.screens.len() as isize;
    (0..count)
      .map(|n| (index as isize + n * step).rem_euclid(count) as usize)
      .find(|&at| self.can_show(at, ctx))
  }

  /// Moves to the current screen's next page, or past its last to the next screen that has something to show. `step` is
  /// 1, or -1 to go back, which comes into a screen at its last page.
  fn step(&mut self, step: isize, ctx: &SystemContext) {
    let count = self.screens.len() as isize;
    if count == 0 {
      return;
    }

    let page = self.page as isize + step;
    if self.player.is_some() && page >= 0 && (page as usize) < self.pages_of(self.current, ctx) {
      self.show(self.current, page as usize, ctx);
      return;
    }

    let from = (self.current as isize + step).rem_euclid(count) as usize;
    if let Some(next) = self.showable_from(from, step, ctx) {
      let page = if step < 0 {
        self.pages_of(next, ctx).saturating_sub(1)
      } else {
        0
      };
      self.show(next, page, ctx);
    }
  }

  /// Shows `page` of screen `index` from the top
  fn show(&mut self, index: usize, page: usize, ctx: &SystemContext) {
    if let Some(player) = &mut self.player {
      player.stop(ctx);
    }
    self.current = index;
    self.page = page;
    let Some(Some(scene)) = self.scenes.get(index) else {
      self.player = None;
      return;
    };
    let mut scene = PlayableScene::new(scene.clone());
    if let AttractScreen::LastScore(player) = self.screens[index]
      && let Some(score) = self.last_scores.get(player)
    {
      scene = scene
        .variable("label", format!("Player {}", player + 1))
        .variable("score", Value::Int(*score as i64));
    } else if self.screens[index] == AttractScreen::Leaderboards
      && let Some(entry) = leaderboard_pages(ctx).into_iter().nth(page)
    {
      scene = scene
        .variable("title", entry.title)
        .variable("name", entry.name)
        .variable("value", entry.value);
    }
    self.player = Some(ScenePlayer::started(scene, ctx));
  }
}

impl System for AttractSystem {
  fn description() -> Option<&'static str> {
    Some("Plays the attract screens, such as the last game's scores, while nothing is running")
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.is(GamePhase::None) && ctx.states.get::<MachineActivity>().running.is_none()
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    let resources = &ctx.resources;
    self.scenes = self
      .screens
      .iter()
      .map(|screen| match screen {
        AttractScreen::Scene(name) => open_scene(resources, name, Sends { variables: &[] }, self.z),
        AttractScreen::LastScore(_) => {
          open_scene(resources, self.last_score_scene, LAST_SCORE_SENDS, self.z)
        }
        AttractScreen::Leaderboards => {
          open_scene(resources, self.leaderboard_scene, LEADERBOARD_SENDS, self.z)
        }
        AttractScreen::PressStart => open_scene(
          resources,
          self.press_start_scene,
          Sends { variables: &[] },
          self.z,
        ),
      })
      .collect();
  }

  /// Picks up on the screen it left, from the top, rather than partway through
  fn on_reactivate(&mut self, ctx: &SystemContext) {
    if self.player.is_some() {
      self.show(self.current, self.page, ctx);
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(ended) = event.downcast_ref::<RoutineCompleted<GameEnding>>() {
      self.last_scores = ended.routine.scores.iter().map(|s| s.score).collect();
      // the scores the players finished with
      if let Some(first) = self
        .screens
        .iter()
        .position(|screen| *screen == AttractScreen::LastScore(0))
      {
        self.show(first, 0, ctx);
      }
    } else if let Some(closed) = event.downcast_ref::<SwitchClosed>()
      && let Some((previous, next)) = &self.flippers
    {
      if previous.matches(&closed.switch) {
        self.step(-1, ctx);
      } else if next.matches(&closed.switch) {
        self.step(1, ctx);
      }
    }
  }

  /// A screen moves on once its scene completes, or once it stops having something to show (press start once a game
  /// can't be started)
  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    match &self.player {
      Some(player) if player.is_complete(ctx) => self.step(1, ctx),
      Some(_) if self.can_show(self.current, ctx) => {}
      _ => {
        if let Some(next) = self.showable_from(self.current, 1, ctx) {
          self.show(next, 0, ctx);
        }
      }
    }
  }
}

/// One of the screens [`AttractSystem`] shows
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttractScreen {
  /// A scene from the app's resources, by name
  Scene(&'static str),
  /// The score player `n` (from 0) finished the last game with: `frontbox/128x32/attract/last_score.scene` unless
  /// [`AttractSystem::last_score_scene`] names another, sent the player's `label` ("Player 1" for player 0) and `score`. Skipped until a game has been played, and for a player who wasn't in it.
  LastScore(usize),
  /// `frontbox/128x32/attract/press_start.scene` unless [`AttractSystem::press_start_scene`] names another, while a game
  /// can be started. Skipped otherwise.
  PressStart,
  /// Every entry on every leaderboard (`LeaderboardsSystem`), one at a time, in the order the boards were added and
  /// best first: `frontbox/128x32/attract/leaderboard.scene` unless [`AttractSystem::leaderboard_scene`] names another,
  /// sent the entry's `title` ("Grand Champion", "High Scores
  /// #1", or the board's name where it keeps a single entry), `name` and `value`. The boards kept for teams come
  /// after those for players on their own, each with "Team" ahead of its `title` and its teammates' initials as
  /// `name` ("TMS & JKL"). Skipped with no leaderboards, or none with an entry.
  Leaderboards,
}

/// What one page of `AttractScreen::Leaderboards` shows
struct LeaderboardPage {
  title: String,
  name: String,
  value: String,
}

/// A page for each entry on each leaderboard, as they stand now. Empty with no `LeaderboardsSystem`.
fn leaderboard_pages(ctx: &SystemContext) -> Vec<LeaderboardPage> {
  let Some(leaderboards) = ctx.systems.get::<LeaderboardsSystem>() else {
    return Vec::new();
  };
  let mut pages = Vec::new();
  for board in leaderboards.boards() {
    for standing in leaderboards.standings(board) {
      pages.push(LeaderboardPage {
        title: board.place_title(standing.rank),
        name: standing.name(),
        value: board.format(standing.value),
      });
    }
  }
  // the boards kept for teams come after, and have no pages until a team has earned a place
  for board in leaderboards.boards() {
    for standing in leaderboards.team_standings(board) {
      pages.push(LeaderboardPage {
        title: format!("{TEAM_TITLE_PREFIX}{}", board.place_title(standing.rank)),
        name: standing.name(),
        value: board.format(standing.value),
      });
    }
  }
  pages
}

const LEADERBOARD_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "title",
      sent_as: VariableType::Text,
      values: &[],
      about: "What the entry holds, e.g. Grand Champion or Loop Champion",
    },
    SentVariable {
      name: "name",
      sent_as: VariableType::Text,
      values: &[],
      about: "The initials of the player who holds it, or of each teammate: TMS & JKL",
    },
    SentVariable {
      name: "value",
      sent_as: VariableType::Text,
      values: &[],
      about: "What they earned, as it's shown: 4,231,890 or 1:05.25",
    },
  ],
};

const LAST_SCORE_SENDS: Sends = Sends {
  variables: &[
    SentVariable {
      name: "label",
      sent_as: VariableType::Text,
      values: &[],
      about: "Who the score is for, e.g. Player 1",
    },
    SentVariable {
      name: "score",
      sent_as: VariableType::Number,
      values: &[],
      about: "The score they finished with",
    },
  ],
};

#[cfg(test)]
mod tests {
  use frontbox_scene::SceneSystem;

  use super::*;

  /// Stands in for the game manager, which owns `GamePhase`
  struct GameOwner;
  impl System for GameOwner {}

  /// One second of a scene, on every light, that says what it is in its layer's name
  fn second_of(name: &str) -> String {
    format!(
      r#"Scene(version: 2, timing: (duration: 1.0), layers: [Lights(surface: Sequence, layer: (name: "{name}", fill: (base: Solid(Fixed(255, 0, 0, 255)))))])"#
    )
  }

  /// A scene that never completes
  fn forever(name: &str) -> String {
    format!(
      r#"Scene(version: 2, layers: [Lights(surface: Sequence, layer: (name: "{name}", fill: (base: Solid(Fixed(255, 0, 0, 255)))))])"#
    )
  }

  /// A context with the bundled scenes, and `scenes` by name
  fn context(scenes: &[(&str, String)]) -> TestContext {
    let mut context = TestContext::default();
    context.insert_system(SceneSystem::new());
    let mut resources = crate::scenes::bundle();
    for (name, source) in scenes {
      resources.add::<frontbox_scene::Scenes>(*name, source.clone());
    }
    context.set_resources(resources);
    context
  }

  fn spawned(context: &TestContext, screens: Vec<AttractScreen>) -> AttractSystem {
    let mut attract = AttractSystem::new(screens);
    attract.on_spawn(&context.sys_ctx());
    tick(&mut attract, context, Duration::ZERO);
    attract
  }

  /// Red, then blue, each a second long
  fn red_and_blue() -> (TestContext, AttractSystem) {
    let context = context(&[
      ("red.scene", second_of("red")),
      ("blue.scene", second_of("blue")),
    ]);
    let attract = spawned(
      &context,
      vec![
        AttractScreen::Scene("red.scene"),
        AttractScreen::Scene("blue.scene"),
      ],
    );
    (context, attract)
  }

  /// The names of the scenes showing
  fn showing(context: &TestContext) -> Vec<String> {
    let names = context.sys_ctx().systems.with::<SceneSystem, _>(|scenes| {
      scenes
        .shown()
        .filter_map(|(_, playback)| playback.scene().layers[0].layer()?.name.clone())
        .collect()
    });
    names.unwrap()
  }

  /// Ticks the scenes, then attract mode, as the run loop would
  fn tick(attract: &mut AttractSystem, context: &TestContext, delta: Duration) {
    context
      .sys_ctx()
      .systems
      .with::<SceneSystem, _>(|scenes| scenes.on_tick(delta, &context.sys_ctx()));
    attract.on_tick(delta, &context.sys_ctx());
  }

  /// Plays out the current scene
  fn second(attract: &mut AttractSystem, context: &TestContext) {
    tick(attract, context, Duration::from_secs(1));
  }

  const SCREENS: [AttractScreen; 3] = [
    AttractScreen::LastScore(0),
    AttractScreen::PressStart,
    AttractScreen::LastScore(1),
  ];

  #[test]
  fn plays_a_scene_until_it_completes() {
    let (context, mut attract) = red_and_blue();
    tick(&mut attract, &context, Duration::from_millis(500));
    assert_eq!(showing(&context), ["red"]);
  }

  #[test]
  fn moves_to_the_next_scene_when_one_completes() {
    let (context, mut attract) = red_and_blue();
    second(&mut attract, &context);
    assert_eq!(showing(&context), ["blue"]);
  }

  #[test]
  fn starts_over_at_the_end_of_the_list() {
    let (context, mut attract) = red_and_blue();
    second(&mut attract, &context);
    second(&mut attract, &context);
    assert_eq!(showing(&context), ["red"]);
  }

  #[test]
  fn a_single_scene_repeats() {
    let context = context(&[("red.scene", second_of("red"))]);
    let mut attract = spawned(&context, vec![AttractScreen::Scene("red.scene")]);
    second(&mut attract, &context);
    tick(&mut attract, &context, Duration::from_millis(500));
    assert_eq!(showing(&context), ["red"]);
  }

  #[test]
  fn a_scene_that_never_completes_holds_the_list_there() {
    let context = context(&[
      ("red.scene", forever("red")),
      ("blue.scene", second_of("blue")),
    ]);
    let mut attract = spawned(
      &context,
      vec![
        AttractScreen::Scene("red.scene"),
        AttractScreen::Scene("blue.scene"),
      ],
    );
    tick(&mut attract, &context, Duration::from_secs(100));
    assert_eq!(showing(&context), ["red"]);
  }

  #[test]
  fn returns_to_the_top_of_the_scene_it_left() {
    let (context, mut attract) = red_and_blue();
    second(&mut attract, &context);
    tick(&mut attract, &context, Duration::from_millis(500));
    attract.on_reactivate(&context.sys_ctx());

    tick(&mut attract, &context, Duration::from_millis(600));
    assert_eq!(
      showing(&context),
      ["blue"],
      "still the second scene, with a whole second to play"
    );
  }

  #[test]
  fn the_flippers_step_back_and_forward() {
    let context = context(&[
      ("red.scene", second_of("red")),
      ("blue.scene", second_of("blue")),
    ]);
    let mut attract = spawned(
      &context,
      vec![
        AttractScreen::Scene("red.scene"),
        AttractScreen::Scene("blue.scene"),
      ],
    )
    .flippers(SwitchQ::name("left"), SwitchQ::name("right"));
    let press = |attract: &mut AttractSystem, name| {
      let switch = Switch {
        name,
        ..Default::default()
      };
      attract.on_event(&SwitchClosed::new(switch), &context.sys_ctx());
      tick(attract, &context, Duration::ZERO);
      showing(&context)
    };

    assert_eq!(press(&mut attract, "right"), ["blue"]);
    assert_eq!(press(&mut attract, "left"), ["red"]);
    assert_eq!(press(&mut attract, "start"), ["red"]);
  }

  #[test]
  fn only_runs_while_no_game_is_running() {
    let mut context = context(&[]);
    let owner = context.insert_system(GameOwner);
    let system = AttractSystem::new(vec![]);
    assert!(system.is_active(&context.svc_ctx().for_system(owner)));

    for phase in [GamePhase::Starting, GamePhase::Active, GamePhase::Ending] {
      context.svc_ctx().for_system(owner).states.set(phase);
      context.apply_states();
      assert!(
        !system.is_active(&context.svc_ctx().for_system(owner)),
        "{phase:?}"
      );
    }

    context
      .svc_ctx()
      .for_system(owner)
      .states
      .set(GamePhase::None);
    context.apply_states();
    assert!(system.is_active(&context.svc_ctx().for_system(owner)));
  }

  #[test]
  fn no_screens_does_nothing() {
    let context = context(&[]);
    let mut attract = spawned(&context, vec![]);
    attract.on_reactivate(&context.sys_ctx());
    tick(&mut attract, &context, Duration::from_millis(16));
    assert!(showing(&context).is_empty());
  }

  #[test]
  fn screens_with_nothing_to_show_are_skipped() {
    let context = context(&[]);
    let attract = spawned(&context, SCREENS.to_vec());
    // no game has been played and none can be started
    assert!(attract.player.is_none());
  }

  #[test]
  fn a_game_ending_shows_its_first_score_then_steps_through_the_rest() {
    let context = context(&[]);
    let mut attract = spawned(&context, SCREENS.to_vec());
    let ending = GameEnding {
      scores: vec![
        crate::PlayerScore {
          team: 0,
          score: 100,
        },
        crate::PlayerScore {
          team: 1,
          score: 200,
        },
      ],
      reason: crate::GameEndReason::Completed,
    };
    attract.on_event(
      &RoutineCompleted {
        routine: ending,
        completion: RoutineCompletion::AllSteps,
      },
      &context.sys_ctx(),
    );
    assert_eq!(attract.current, 0);
    attract.step(1, &context.sys_ctx());
    assert_eq!(attract.current, 2);
    attract.step(1, &context.sys_ctx());
    assert_eq!(attract.current, 0);
    attract.step(-1, &context.sys_ctx());
    assert_eq!(attract.current, 2);
  }

  #[test]
  fn the_bundled_scenes_fit_what_is_sent_and_complete() {
    let resources = crate::scenes::bundle();
    let last_score = Scene::open(&resources, LAST_SCORE_SCENE).unwrap();
    let leaderboard = Scene::open(&resources, LEADERBOARD_SCENE).unwrap();
    let press_start = Scene::open(&resources, PRESS_START_SCENE).unwrap();
    assert_eq!(LAST_SCORE_SENDS.check(&last_score), []);
    assert_eq!(LEADERBOARD_SENDS.check(&leaderboard), []);
    for scene in [last_score, leaderboard, press_start] {
      assert!(scene.timing.and_then(|timing| timing.length()).is_some());
    }
  }

  #[test]
  fn leaderboards_are_stepped_through_an_entry_at_a_time() {
    use std::sync::LazyLock;

    static SCORES: LazyLock<crate::Leaderboard<u64>> = LazyLock::new(|| {
      crate::Leaderboard::highest("High Scores", 2)
        .key("attract_scores")
        .rank_titles(["Grand Champion"])
        .defaults([("AAA", 2_000), ("BBB", 1_000)])
    });
    static LOOPS: LazyLock<crate::Leaderboard<u32>> = LazyLock::new(|| {
      crate::Leaderboard::highest("Loop Champion", 1)
        .key("attract_loops")
        .defaults([("CCC", 7)])
    });
    static EMPTY: LazyLock<crate::Leaderboard<u32>> =
      LazyLock::new(|| crate::Leaderboard::highest("Empty", 1).key("attract_empty"));

    let mut context = context(&[]);
    let path = std::env::temp_dir().join(format!("frontbox-attract-{}.toml", std::process::id()));
    let _ = std::fs::remove_file(&path);
    context.insert_system(
      LeaderboardsSystem::new(&path)
        .board(&SCORES)
        .board(&EMPTY)
        .board(&LOOPS),
    );
    let screens = vec![
      AttractScreen::Scene("frontbox/128x32/attract/press_start.scene"),
      AttractScreen::Leaderboards,
    ];
    let mut attract = spawned(&context, screens);
    let ctx = context.sys_ctx();

    let pages = leaderboard_pages(&ctx);
    let shown: Vec<_> = pages
      .iter()
      .map(|p| (p.title.as_str(), p.name.as_str(), p.value.as_str()))
      .collect();
    assert_eq!(
      shown,
      [
        ("Grand Champion", "AAA", "2,000"),
        ("High Scores #1", "BBB", "1,000"),
        ("Loop Champion", "CCC", "7"),
      ]
    );

    let at = |attract: &mut AttractSystem, step| {
      attract.step(step, &ctx);
      (attract.current, attract.page)
    };
    assert_eq!((attract.current, attract.page), (0, 0));
    assert_eq!(at(&mut attract, 1), (1, 0));
    assert_eq!(at(&mut attract, 1), (1, 1));
    assert_eq!(at(&mut attract, 1), (1, 2));
    assert_eq!(at(&mut attract, 1), (0, 0));
    // going back comes in at the last entry
    assert_eq!(at(&mut attract, -1), (1, 2));
    assert_eq!(at(&mut attract, -1), (1, 1));
  }
}
