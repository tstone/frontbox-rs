use frontbox_core::prelude::*;

use crate::{PointsAdded, Scores};

/// Keeps each team's score, and what its points are multiplied by. A game manager spawns it as its public child
/// (`ctx.systems.spawn_public`), so every system finds it, and tells it how many teams there are, which one is up, and when a turn is tilted. It knows nothing of players: a player's
/// score is their team's (`GameSession` says which team that is).
///
/// Rules code scores with `ctx.add_points` (`ScoreExt`). Points go to the team that's
/// up, and are ignored for the rest of a tilted turn.
///
/// ## Outputs
/// - Event: `PointsAdded` - Emitted for each award, with what the team received and its new score.
/// - State: [`Scores`] - Each team's score, for a display to show.
pub struct ScoreSystem {
  handle: SystemHandle,
  /// By team index
  teams: Vec<TeamScore>,
  team_up: u8,
  /// Whether the turn in progress was tilted. Points are ignored until the next team is up.
  tilted: bool,
}

impl ScoreSystem {
  pub fn new() -> Self {
    Self {
      handle: SystemHandle::default(),
      teams: Vec::new(),
      team_up: 0,
      tilted: false,
    }
  }

  /// How many teams are scored for. A team added starts with no points, and one removed loses its score.
  pub fn set_team_count(&mut self, count: u8, ctx: &ServiceContext) {
    self.teams.resize(
      count as usize,
      TeamScore {
        score: 0,
        multiplier: 1.0,
      },
    );
    self.publish(ctx);
  }

  /// The team that points go to from now on, as its turn starts. Points are no longer ignored after a tilt.
  pub fn set_team_up(&mut self, team: u8) {
    self.team_up = team;
    self.tilted = false;
  }

  /// The turn in progress was tilted: points are ignored until [`set_team_up`](Self::set_team_up) is next called
  pub fn set_tilted(&mut self) {
    self.tilted = true;
  }

  /// The game is over: no teams, and no scores
  pub fn reset(&mut self, ctx: &ServiceContext) {
    self.teams.clear();
    self.team_up = 0;
    self.tilted = false;
    self.publish(ctx);
  }

  /// Adds points to the team that's up, multiplied by its multiplier. Does nothing in a tilted turn, or with no team.
  pub fn add_points(&mut self, points: u64, ctx: &ServiceContext) {
    if self.tilted {
      log::debug!(target: "frontbox::score", "{} points ignored, the turn was tilted", points);
      return;
    }
    let team_up = self.team_up;
    let Some(team) = self.teams.get_mut(team_up as usize) else {
      return;
    };
    // f64 holds integers exactly up to 2^53, so an award isn't rounded at a multiplier of 1.0
    let points_received = (points as f64 * team.multiplier as f64) as u64;
    team.score = team.score.saturating_add(points_received);

    ctx.for_system(self.handle).emit(PointsAdded {
      team: team_up,
      points_received,
      total_points: team.score,
    });
    self.publish(ctx);
  }

  /// What points are multiplied by as they're added, for the team that's up. It stays until cleared.
  pub fn set_multiplier(&mut self, multiplier: f32) {
    if let Some(team) = self.teams.get_mut(self.team_up as usize) {
      team.multiplier = multiplier;
    }
  }

  pub fn clear_multiplier(&mut self) {
    self.set_multiplier(1.0);
  }

  /// What points are multiplied by for the team that's up. 1.0 unless it was set.
  pub fn multiplier(&self) -> f32 {
    self
      .teams
      .get(self.team_up as usize)
      .map_or(1.0, |team| team.multiplier)
  }

  pub fn score(&self, team: u8) -> Option<u64> {
    Some(self.teams.get(team as usize)?.score)
  }

  /// The score of the team that's up. `None` with no game started.
  pub fn current_score(&self) -> Option<u64> {
    self.score(self.team_up)
  }

  /// Each team's score, by team index
  pub fn scores(&self) -> Vec<u64> {
    self.teams.iter().map(|team| team.score).collect()
  }

  /// Sets [`Scores`] to each team's score now. Called after anything that changes one.
  fn publish(&self, ctx: &ServiceContext) {
    ctx
      .for_system(self.handle)
      .states
      .set(Scores(self.scores()));
  }
}

impl Default for ScoreSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for ScoreSystem {
  fn description() -> Option<&'static str> {
    Some("Keeps each team's score, and adds the points the game awards")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }
}

#[derive(Clone)]
struct TeamScore {
  score: u64,
  multiplier: f32,
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Two teams, with the first up
  fn scoring() -> (ScoreSystem, TestContext) {
    let ctx = TestContext::default();
    let mut score = ScoreSystem::new();
    score.set_team_count(2, &ctx.svc_ctx());
    score.set_team_up(0);
    (score, ctx)
  }

  #[test]
  fn each_teams_score_is_published() {
    // a state is set by a system that's been spawned, which this stands in for
    struct Owner;
    impl System for Owner {}

    let mut ctx = TestContext::default();
    let owner = ctx.insert_system(Owner);
    let mut score = ScoreSystem::new();
    score.on_spawn(&ctx.svc_ctx().for_system(owner));
    score.set_team_count(2, &ctx.svc_ctx());
    score.add_points(100, &ctx.svc_ctx());
    ctx.apply_states();
    assert_eq!(ctx.sys_ctx().states.get::<Scores>(), Scores(vec![100, 0]));

    score.reset(&ctx.svc_ctx());
    ctx.apply_states();
    assert_eq!(ctx.sys_ctx().states.get::<Scores>(), Scores(Vec::new()));
  }

  #[test]
  fn points_go_to_the_team_that_is_up() {
    let (mut score, ctx) = scoring();
    score.add_points(100, &ctx.svc_ctx());
    score.set_team_up(1);
    score.add_points(30, &ctx.svc_ctx());

    assert_eq!(score.scores(), vec![100, 30]);
    assert_eq!(score.current_score(), Some(30));
  }

  #[test]
  fn points_added_says_what_the_team_received_and_its_score() {
    let (mut score, mut ctx) = scoring();
    score.add_points(100, &ctx.svc_ctx());
    score.set_multiplier(2.0);
    score.add_points(10, &ctx.svc_ctx());

    let added: Vec<_> = ctx
      .events_emitted()
      .iter()
      .filter_map(|e| e.event.downcast_ref::<PointsAdded>())
      .map(|e| (e.team, e.points_received, e.total_points))
      .collect();
    assert_eq!(added, vec![(0, 100, 100), (0, 20, 120)]);
  }

  #[test]
  fn a_multiplier_is_the_teams_own_and_stays_until_cleared() {
    let (mut score, ctx) = scoring();
    score.set_multiplier(3.0);
    score.set_team_up(1);
    assert_eq!(score.multiplier(), 1.0);
    score.add_points(10, &ctx.svc_ctx());

    score.set_team_up(0);
    score.add_points(10, &ctx.svc_ctx());
    score.clear_multiplier();
    score.add_points(10, &ctx.svc_ctx());
    assert_eq!(score.scores(), vec![40, 10]);
  }

  #[test]
  fn points_are_ignored_after_a_tilt_until_the_next_team_is_up() {
    let (mut score, ctx) = scoring();
    score.add_points(100, &ctx.svc_ctx());
    score.set_tilted();
    score.add_points(50, &ctx.svc_ctx());
    assert_eq!(score.score(0), Some(100));

    score.set_team_up(0);
    score.add_points(10, &ctx.svc_ctx());
    assert_eq!(score.score(0), Some(110));
  }

  #[test]
  fn a_large_award_is_not_rounded() {
    let (mut score, ctx) = scoring();
    score.add_points(5_000_000_001, &ctx.svc_ctx());
    assert_eq!(score.score(0), Some(5_000_000_001));
  }

  #[test]
  fn the_score_stops_at_the_maximum() {
    let (mut score, ctx) = scoring();
    score.add_points(u64::MAX, &ctx.svc_ctx());
    score.add_points(100, &ctx.svc_ctx());
    assert_eq!(score.score(0), Some(u64::MAX));
  }

  #[test]
  fn points_with_no_team_are_ignored() {
    let mut score = ScoreSystem::new();
    let mut ctx = TestContext::default();
    score.add_points(100, &ctx.svc_ctx());
    assert!(ctx.events_emitted().is_empty());
    assert_eq!(score.current_score(), None);
  }

  #[test]
  fn a_team_added_keeps_the_others_scores_and_a_reset_clears_them() {
    let (mut score, ctx) = scoring();
    score.add_points(100, &ctx.svc_ctx());
    score.set_team_count(3, &ctx.svc_ctx());
    assert_eq!(score.scores(), vec![100, 0, 0]);

    score.reset(&ctx.svc_ctx());
    assert!(score.scores().is_empty());
  }
}
