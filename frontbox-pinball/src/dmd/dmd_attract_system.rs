use frontbox_core::prelude::*;
use frontbox_display::menu::DmdMenuSystem;
use frontbox_display::prelude::*;

use crate::dmd::open_scene;
use crate::{
  GameEnding, GamePhase, LeaderboardsSystem, MachineActivity, PlayerEntry, TEAM_TITLE_PREFIX,
};

const LAST_SCORE_SCENE: &str = "frontbox/128x32/attract/last_score.scene";
const LEADERBOARD_SCENE: &str = "frontbox/128x32/attract/leaderboard.scene";
const PRESS_START_SCENE: &str = "frontbox/128x32/attract/press_start.scene";

/// Attract mode on the DMD: while no game is running and the operator menu isn't open, shows a list of screens one after
/// another, and starts over at the end of the list. The flipper buttons step back and forward
/// through them. When a game ends, it goes to the first of the last game's scores. A scene that plays a set number of
/// times stays up until it ends; every other screen is shown for the same time. `Leaderboards` is a screen for each
/// entry on each leaderboard, one after another.
///
/// ```rust,ignore
/// app.system(
///   DmdAttractSystem::new(vec![
///     AttractScreen::Scene("dmd/title.scene"),
///     AttractScreen::LastScore(0),
///     AttractScreen::PressStart,
///     AttractScreen::LastScore(1),
///     AttractScreen::Leaderboards,
///   ])
///   .flippers(cabinet::LEFT_FLIPPER.name, cabinet::RIGHT_FLIPPER.name),
/// );
/// ```
pub struct DmdAttractSystem {
  screens: Vec<AttractScreen>,
  /// Each screen's scene, opened when the system spawns. `None` for one that couldn't be, which is skipped.
  scenes: Vec<Option<Scene>>,
  /// The switches that step back and forward through the screens
  flippers: Option<(&'static str, &'static str)>,
  screen_duration: Duration,
  z: i8,
  /// The screen that's shown, or is shown next if none is
  current: usize,
  /// Which of the current screen's pages is shown. Only `Leaderboards` has more than one.
  page: usize,
  player: Option<ScenePlayer>,
  last_scores: Vec<u64>,
  timer_id: Option<u64>,
}

impl DmdAttractSystem {
  pub fn new(screens: Vec<AttractScreen>) -> Self {
    Self {
      screens,
      scenes: Vec::new(),
      flippers: None,
      screen_duration: Duration::from_secs(6),
      z: 0,
      current: 0,
      page: 0,
      player: None,
      last_scores: Vec::new(),
      timer_id: None,
    }
  }

  /// The switches that step back (`previous`) and forward (`next`) through the screens, such as the flipper buttons
  pub fn flippers(mut self, previous: &'static str, next: &'static str) -> Self {
    self.flippers = Some((previous, next));
    self
  }

  /// How long each screen that loops or doesn't animate is shown. 6 seconds unless this says otherwise.
  pub fn screen_duration(mut self, duration: Duration) -> Self {
    self.screen_duration = duration;
    self
  }

  /// Draws the screens at `z` among everything on the display. 0 unless this says otherwise.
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

  /// How long screen `index` is shown: a scene that plays a set number of times, until it ends
  fn duration_of(&self, index: usize) -> Duration {
    self
      .scenes
      .get(index)
      .and_then(|scene| scene.as_ref()?.timing?.length())
      .map_or(self.screen_duration, Duration::from_secs_f32)
  }

  /// Moves on after the current screen's time, counting from now
  fn schedule_next(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.timer_id.take());
    let duration = self.duration_of(self.current);
    self.timer_id = Some(ctx.timers.start(NextScreen, Timer::Once(duration)));
  }
}

impl System for DmdAttractSystem {
  fn description() -> Option<&'static str> {
    Some(
      "Shows the attract screens on the DMD, such as the last game's scores, while no game is running",
    )
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.is(GamePhase::None)
      && !ctx.states.get::<MachineActivity>().is_non_game()
      && !ctx
        .systems
        .get::<DmdMenuSystem>()
        .is_some_and(|menu| menu.is_active(ctx))
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    let resources = &ctx.resources;
    self.scenes = self
      .screens
      .iter()
      .map(|screen| match screen {
        AttractScreen::Scene(name) => open_scene(resources, name, Sends { variables: &[] }, self.z),
        AttractScreen::LastScore(_) => {
          open_scene(resources, LAST_SCORE_SCENE, LAST_SCORE_SENDS, self.z)
        }
        AttractScreen::Leaderboards => {
          open_scene(resources, LEADERBOARD_SCENE, LEADERBOARD_SENDS, self.z)
        }
        AttractScreen::PressStart => open_scene(
          resources,
          PRESS_START_SCENE,
          Sends { variables: &[] },
          self.z,
        ),
      })
      .collect();
    self.schedule_next(ctx);
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.schedule_next(ctx);
  }

  fn on_deactivate(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.timer_id.take());
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<NextScreen>() {
      self.step(1, ctx);
      self.schedule_next(ctx);
    } else if let Some(ended) = event.downcast_ref::<RoutineCompleted<GameEnding>>() {
      self.last_scores = ended.routine.scores.iter().map(|s| s.score).collect();
      // the scores the players finished with
      if let Some(first) = self
        .screens
        .iter()
        .position(|screen| *screen == AttractScreen::LastScore(0))
      {
        self.show(first, 0, ctx);
        self.schedule_next(ctx);
      }
    } else if let Some(closed) = event.downcast_ref::<SwitchClosed>()
      && let Some((previous, next)) = self.flippers
    {
      if closed.switch.name == previous {
        self.step(-1, ctx);
        self.schedule_next(ctx);
      } else if closed.switch.name == next {
        self.step(1, ctx);
        self.schedule_next(ctx);
      }
    }
  }

  /// A screen that stops having something to show (press start once a game can't be started) moves on
  fn on_tick(&mut self, _delta: Duration, ctx: &SystemContext) {
    if self.player.is_none() || !self.can_show(self.current, ctx) {
      if let Some(next) = self.showable_from(self.current, 1, ctx) {
        self.show(next, 0, ctx);
      }
    }
  }
}

/// One of the screens [`DmdAttractSystem`] shows
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttractScreen {
  /// A scene from the app's resources, by name
  Scene(&'static str),
  /// The score player `n` (from 0) finished the last game with: `frontbox/128x32/attract/last_score.scene`, sent the
  /// player's `label` ("Player 1" for player 0) and `score`. Skipped until a game has been played, and for a player who wasn't in it.
  LastScore(usize),
  /// `frontbox/128x32/attract/press_start.scene`, while a game can be started. Skipped otherwise.
  PressStart,
  /// Every entry on every leaderboard (`LeaderboardsSystem`), one at a time, in the order the boards were added and
  /// best first: `frontbox/128x32/attract/leaderboard.scene`, sent the entry's `title` ("Grand Champion", "High Scores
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

#[derive(serde::Serialize, Event)]
struct NextScreen;

#[cfg(test)]
mod tests {
  use frontbox_scene::SceneSystem;

  use super::*;

  fn spawned(context: &mut TestContext, screens: Vec<AttractScreen>) -> DmdAttractSystem {
    context.insert_system(SceneSystem::new());
    context.set_resources(crate::dmd::bundle());
    let mut attract = DmdAttractSystem::new(screens);
    attract.on_spawn(&context.sys_ctx());
    attract.on_tick(Duration::ZERO, &context.sys_ctx());
    attract
  }

  const SCREENS: [AttractScreen; 3] = [
    AttractScreen::LastScore(0),
    AttractScreen::PressStart,
    AttractScreen::LastScore(1),
  ];

  #[test]
  fn screens_with_nothing_to_show_are_skipped() {
    let mut context = TestContext::default();
    let attract = spawned(&mut context, SCREENS.to_vec());
    // no game has been played and none can be started
    assert!(attract.player.is_none());
  }

  #[test]
  fn a_game_ending_shows_its_first_score_then_steps_through_the_rest() {
    let mut context = TestContext::default();
    let mut attract = spawned(&mut context, SCREENS.to_vec());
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
  fn the_bundled_scenes_fit_what_is_sent() {
    let resources = crate::dmd::bundle();
    assert_eq!(
      LAST_SCORE_SENDS.check(&Scene::open(&resources, LAST_SCORE_SCENE).unwrap()),
      []
    );
    assert_eq!(
      LEADERBOARD_SENDS.check(&Scene::open(&resources, LEADERBOARD_SCENE).unwrap()),
      []
    );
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

    let mut context = TestContext::default();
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
    let mut attract = spawned(&mut context, screens);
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

    let at = |attract: &mut DmdAttractSystem, step| {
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
