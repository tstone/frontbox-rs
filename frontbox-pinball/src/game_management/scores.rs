use frontbox_core::prelude::*;

/// Each team's score, by team index, set by `ScoreSystem`. Empty while no game is running. Read it with
/// `ctx.states.get::<Scores>()`, or watch `StateChanged<Scores>`. A player's score is their team's (`GameSession` says
/// which team that is).
#[derive(State, Serialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct Scores(pub Vec<u64>);
