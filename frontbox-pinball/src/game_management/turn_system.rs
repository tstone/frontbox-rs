use std::collections::VecDeque;
use std::time::Instant;

use frontbox_core::prelude::*;

use crate::ball_management::{
  BallEnteredPlay, BallManagerExt, BallSearchFailed, BallsExitedPlay, Launch,
};
use crate::*;

/// How often an active turn checks for no ball in play without a drain having been reported
const IN_PLAY_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Runs one turn at a time: the serve, going active, drains, `TurnEnding`, and waiting for the balls to come home. A
/// game manager spawns it as its child, starts each turn with [`start`](Self::start), and picks who is up next when it
/// hears `TurnCompleted`. It knows nothing of players or groups: the game activates whoever is up before starting the
/// turn, and a routine's participants are whichever systems are active.
///
/// ## Outputs
/// Each turn goes through these, in order:
/// - Routine: `TurnStarting` - Started as the turn starts. The ball is ejected on its `RoutineCompleted`, so
///   participants can hold the serve (e.g. a player-up display). A served ball that drains before the turn goes active
///   is served again.
/// - Event: `TurnActive` - Emitted once per turn, when the served ball enters play (`BallEnteredPlay`), or on the first
///   ball in play switch hit, whichever comes first.
/// - Routine: `BallDraining` - Started for each drain (`BallsExitedPlay`), so its participants can save the ball. A
///   participant halting it saves the drain. A drain while another is being decided waits its turn. Also started if
///   nothing is in play or held for a couple of seconds and no drain was reported, so a ball that never made it into
///   play (e.g. a failed trough eject) can't leave the turn stuck.
/// - A lost ball (`BallSearchFailed` with nothing left in play) is replaced from the trough during a turn, and isn't
///   waited for after one.
/// - A drain while the coin door is open (`CoinDoor`) starts no `BallDraining`, with
///   `configs::IGNORE_DRAINS_WITH_COIN_DOOR_OPEN`: the ball is put back into play, as it was most likely an operator
///   taking out a stuck ball.
/// - A ball that drains while the game is paused (`GamePhase::Paused`) is put back into play when the game picks up
///   again, for the player to launch: they couldn't play it.
/// - Routine: `TurnEnding` - Started once a drain that left no ball in play completes without being halted, or at once
///   when the turn is ended from outside ([`end`](Self::end), on a tilt). Modes clean up on its `RoutineStarted`.
/// - Event: `TurnCompleted` - Emitted once `TurnEnding` has completed and no ball is left in play. Not emitted for a
///   turn that was [aborted](Self::abort).
///
/// ## States
/// - `TurnPhase` - The turn's Starting, Active, and Ending. It stays Ending between turns, until the next one starts
///   or the game manager [clears](Self::clear) it.
///
/// ## Requires
/// - A `BallManager` at the root
pub struct TurnSystem {
  handle: SystemHandle,
  ball_in_play_switches: SwitchQ,
  /// Where the turn is at. `TurnPhase` is set from it, but reads as its old value until the run loop gets to it.
  phase: Phase,
  /// The `TurnPhase` last set, other than `Paused`, to go back to after a pause
  turn_phase: TurnPhase,
  /// Balls in play when the game was paused, to tell how many drained during the pause
  in_play_when_paused: u8,
  /// Who the turn in progress is for, copied into its routines and events
  turn: Turn,
  /// Drains waiting for the one being decided, oldest first
  pending_drains: VecDeque<BallDraining>,
  /// When the turn became active, for `metrics::BALL_TIME`
  active_at: Option<Instant>,
  /// While the turn is active, the timer that checks for no ball in play without a drain having been reported
  in_play_check_timer: Option<u64>,
  /// Whether the last of those checks found no ball in play
  found_no_ball_in_play: bool,
}

impl TurnSystem {
  /// `ball_in_play_switches` are the playfield switches a ball in play hits. The first one hit makes a turn active,
  /// if the served ball wasn't seen entering play first.
  pub fn new(ball_in_play_switches: SwitchQ) -> Self {
    Self {
      handle: SystemHandle::default(),
      ball_in_play_switches,
      phase: Phase::Idle,
      turn_phase: TurnPhase::None,
      in_play_when_paused: 0,
      turn: Turn {
        player: 0,
        team: 0,
        number: 0,
        reason: TurnStartReason::Ordered,
      },
      pending_drains: VecDeque::new(),
      active_at: None,
      in_play_check_timer: None,
      found_no_ball_in_play: false,
    }
  }

  /// Starts a turn: `TurnStarting` runs, then the ball is served. Whoever is up should be active by now, as its
  /// systems are the routine's participants. A turn still in progress is dropped.
  pub fn start(&mut self, turn: Turn, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    log::info!(target: "frontbox::turn", "Transitioning current turn to starting");
    self.turn = turn;
    self.pending_drains.clear();
    self.set_phase(Phase::Starting { served: false }, ctx);
    ctx.routines.start(TurnStarting {
      player: turn.player,
      team: turn.team,
      turn: turn.number,
      reason: turn.reason,
    });

    ctx.emit(Synchronize);
  }

  /// Whether a ball is being played: the turn's ball has been served, and the turn isn't ending
  pub fn is_playing(&self) -> bool {
    matches!(
      self.phase,
      Phase::Starting { served: true } | Phase::Active { .. }
    )
  }

  /// Ends the turn from outside, through `TurnEnding`: on a tilt, say. A drain being decided is dropped, and drains
  /// from then on can't be saved. Does nothing unless a ball [is being played](Self::is_playing).
  pub fn end(&mut self, reason: TurnEndReason, ctx: &ServiceContext) {
    if !self.is_playing() {
      log::info!(target: "frontbox::turn", "Asked to end a turn with no ball being played, ignored");
      return;
    }
    // a drain being decided completes on its own, and is ignored as the turn is ending
    self.pending_drains.clear();
    self.transition_to_ending(reason, ctx);
  }

  /// Drops the turn in progress without `TurnEnding` and without `TurnCompleted`, for a game that was quit. The turn's
  /// routines still running complete on their own, and are ignored. `TurnPhase` is left at Ending.
  pub fn abort(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    self.pending_drains.clear();
    self.active_at = None;
    self.set_phase(Phase::Idle, ctx);
    self.set_turn_phase(TurnPhase::Ending, ctx);
  }

  /// The game is over, so no turn is in progress: `TurnPhase` goes back to None
  pub fn clear(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    self.pending_drains.clear();
    self.active_at = None;
    self.set_phase(Phase::Idle, ctx);
    self.set_turn_phase(TurnPhase::None, ctx);
  }

  fn set_turn_phase(&mut self, turn_phase: TurnPhase, ctx: &SystemContext) {
    self.turn_phase = turn_phase;
    ctx.states.set(turn_phase);
  }

  /// Moves to `phase`, setting `TurnPhase` to match. Going idle leaves `TurnPhase` as it was, for the caller to set.
  fn set_phase(&mut self, phase: Phase, ctx: &SystemContext) {
    if !matches!(phase, Phase::Active { .. }) {
      ctx.timers.cancel(self.in_play_check_timer.take());
    }
    self.phase = phase;
    match phase {
      Phase::Idle => {}
      Phase::Starting { .. } => self.set_turn_phase(TurnPhase::Starting, ctx),
      Phase::Active { .. } => self.set_turn_phase(TurnPhase::Active, ctx),
      Phase::Ending { .. } => self.set_turn_phase(TurnPhase::Ending, ctx),
    }
  }

  fn serve_ball(&mut self, ctx: &SystemContext) {
    log::info!(target: "frontbox::turn", "Serving the ball");
    self.phase = Phase::Starting { served: true };
    if let Some(mut ball_manager) = ctx.ball_manager() {
      ball_manager.eject(Launch::Player, ctx.into());
    }
  }

  /// The last ball in play was lost (a ball search couldn't find it). The player didn't lose it, so they keep the turn.
  fn replace_lost_ball(&mut self, ctx: &SystemContext) {
    log::info!(target: "frontbox::turn", "Last ball in play was lost, putting another into play");
    if let Some(mut ball_manager) = ctx.ball_manager() {
      ball_manager.eject(Launch::Auto, ctx.into());
    }
  }

  fn transition_to_active(&mut self, ctx: &SystemContext) {
    log::info!(target: "frontbox::turn", "Transitioning current turn to active");
    self.set_phase(
      Phase::Active {
        deciding_drain: false,
      },
      ctx,
    );
    self.found_no_ball_in_play = false;
    self.in_play_check_timer = Some(
      ctx
        .timers
        .start(CheckBallsInPlay, Timer::Forever(IN_PLAY_CHECK_INTERVAL)),
    );
    self.active_at = Some(Instant::now());
    ctx.emit(TurnActive {
      player: self.turn.player,
      team: self.turn.team,
      turn: self.turn.number,
    });
  }

  /// Balls left play. The routine's participants decide whether the drain stands; one that's already being decided
  /// goes first, as only one routine of a type runs at a time.
  fn drained(&mut self, count: u8, in_play: u8, deciding_drain: bool, ctx: &SystemContext) {
    if ctx.states.is(CoinDoor::Open) && ctx.config.get(&configs::IGNORE_DRAINS_WITH_COIN_DOOR_OPEN)
    {
      log::info!(target: "frontbox::turn", "{} ball(s) drained with the coin door open, putting them back into play", count);
      if let Some(mut ball_manager) = ctx.ball_manager() {
        ball_manager.eject_many(count, Launch::Auto, ctx.into());
      }
      return;
    }

    let draining = BallDraining {
      player: self.turn.player,
      team: self.turn.team,
      turn: self.turn.number,
      count,
      in_play,
    };
    if deciding_drain {
      log::info!(target: "frontbox::turn", "{} ball(s) drained while deciding another drain, waiting", count);
      self.pending_drains.push_back(draining);
    } else {
      self.start_ball_draining(draining, ctx);
    }
  }

  /// Catches a turn left with no ball without a drain being reported (e.g. its last ball was locked). With no drain
  /// being decided and no ball on its way into play, finding nothing in play (held balls included) on two checks in a
  /// row is treated as a drain.
  fn check_balls_in_play(&mut self, deciding_drain: bool, ctx: &SystemContext) {
    let none_in_play = !deciding_drain && self.balls_in_play(ctx) == 0 && !self.ejects_pending(ctx);
    if none_in_play && self.found_no_ball_in_play {
      log::warn!(target: "frontbox::turn", "No ball in play and no drain reported, treating it as a drain");
      self.found_no_ball_in_play = false;
      self.drained(1, 0, deciding_drain, ctx);
    } else {
      self.found_no_ball_in_play = none_in_play;
    }
  }

  fn start_ball_draining(&mut self, draining: BallDraining, ctx: &SystemContext) {
    log::info!(target: "frontbox::turn", "{} ball(s) drained, {} left in play", draining.count, draining.in_play);
    self.phase = Phase::Active {
      deciding_drain: true,
    };
    ctx.routines.start(draining);
  }

  fn drain_decided(&mut self, done: &RoutineCompleted<BallDraining>, ctx: &SystemContext) {
    self.phase = Phase::Active {
      deciding_drain: false,
    };
    match done.completion {
      RoutineCompletion::Halted => {
        log::info!(target: "frontbox::turn", "Drain was saved")
      }
      RoutineCompletion::AllSteps if self.balls_in_play(ctx) == 0 && !self.ejects_pending(ctx) => {
        self.pending_drains.clear();
        self.transition_to_ending(TurnEndReason::Drained, ctx.into());
        return;
      }
      // never cancelled
      RoutineCompletion::AllSteps | RoutineCompletion::Cancelled => {}
    }
    if let Some(next) = self.pending_drains.pop_front() {
      self.start_ball_draining(next, ctx);
    }
  }

  fn transition_to_ending(&mut self, reason: TurnEndReason, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    log::info!(target: "frontbox::turn", "Transitioning current turn to ending ({:?})", reason);
    self.set_phase(
      Phase::Ending {
        reason,
        routine_completed: false,
      },
      ctx,
    );
    self.cancel_ejects(ctx);
    if let Some(active_at) = self.active_at.take() {
      ctx.metrics.record(&metrics::BALL_TIME, active_at.elapsed());
    }
    ctx.routines.start(TurnEnding {
      player: self.turn.player,
      team: self.turn.team,
      turn: self.turn.number,
      reason,
    });
  }

  /// `TurnEnding` completed. The turn is over once no ball is left in play: balls released during the routine, or
  /// still rolling down after a tilt, are waited for.
  fn turn_ending_completed(&mut self, reason: TurnEndReason, ctx: &SystemContext) {
    let in_play = self.balls_in_play(ctx);
    if in_play > 0 {
      log::info!(target: "frontbox::turn", "Waiting for {} ball(s) to leave play before the turn is over", in_play);
      self.phase = Phase::Ending {
        reason,
        routine_completed: true,
      };
    } else {
      self.complete(reason, ctx);
    }
  }

  /// The turn is over, and the game manager picks who is up next. `TurnPhase` stays Ending until then.
  fn complete(&mut self, reason: TurnEndReason, ctx: &SystemContext) {
    log::info!(target: "frontbox::turn", "Turn completed ({:?})", reason);
    self.set_phase(Phase::Idle, ctx);
    ctx.emit(TurnCompleted { reason });
  }

  /// Play has stopped: no more balls are launched, and a ball left in the plunge lane serves the next turn
  fn cancel_ejects(&self, ctx: &SystemContext) {
    if let Some(mut ball_manager) = ctx.ball_manager() {
      ball_manager.cancel_ejects(ctx.into());
    }
  }

  fn balls_in_play(&self, ctx: &SystemContext) -> u8 {
    ctx
      .ball_manager()
      .map(|ball_manager| ball_manager.balls_in_play(ctx.into()))
      .unwrap_or(0)
  }

  fn ejects_pending(&self, ctx: &SystemContext) -> bool {
    ctx
      .ball_manager()
      .is_some_and(|ball_manager| ball_manager.ejects_pending())
  }
}

impl System for TurnSystem {
  fn description() -> Option<&'static str> {
    Some("Runs each turn: serves the ball, decides whether a drain stands, and ends the turn")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  /// The game was paused: systems that run during a turn stop until it picks up again
  fn on_deactivate(&mut self, ctx: &SystemContext) {
    if self.turn_phase != TurnPhase::None {
      ctx.states.set(TurnPhase::Paused);
    }
    self.in_play_when_paused = self.balls_in_play(ctx);
  }

  /// The game picked up again. Nothing was heard during the pause, so the turn catches up from where the balls are
  /// now.
  fn on_reactivate(&mut self, ctx: &SystemContext) {
    ctx.states.set(self.turn_phase);
    let in_play = self.balls_in_play(ctx);
    match self.phase {
      Phase::Starting { served: true } if in_play == 0 && !self.ejects_pending(ctx) => {
        log::info!(target: "frontbox::turn", "Served ball drained while paused, serving again");
        self.serve_ball(ctx);
      }
      Phase::Active { .. } => {
        // a drain being decided when the game paused is checked for again, as any drain with no report is
        self.phase = Phase::Active {
          deciding_drain: false,
        };
        self.pending_drains.clear();
        self.found_no_ball_in_play = false;
        // the player couldn't play them, so they didn't lose them
        let drained = self.in_play_when_paused.saturating_sub(in_play);
        if drained > 0 {
          log::info!(target: "frontbox::turn", "{} ball(s) drained while paused, putting them back into play", drained);
          if let Some(mut ball_manager) = ctx.ball_manager() {
            ball_manager.eject_many(drained, Launch::Player, ctx.into());
          }
        }
      }
      Phase::Ending {
        reason,
        routine_completed: true,
      } if in_play == 0 => self.complete(reason, ctx),
      _ => {}
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    match self.phase {
      Phase::Idle => {}
      Phase::Starting { served: false } => {
        if event.is::<RoutineCompleted<TurnStarting>>() {
          self.serve_ball(ctx);
        }
      }
      Phase::Starting { served: true } => {
        if event.is::<BallEnteredPlay>() {
          log::debug!(target: "frontbox::turn", "Active caused by ball entering play");
          self.transition_to_active(ctx);
        } else if let Some(e) = event.downcast_ref::<SwitchClosed>()
          && self.ball_in_play_switches.matches(&e.switch)
        {
          log::debug!(target: "frontbox::turn", "Active caused by switch: {}", e.switch.name);
          self.transition_to_active(ctx);
        } else if is_last_ball_gone(event) {
          // The served ball came back before the turn went active (e.g. straight down the drain from a weak plunge), or
          // was lost
          log::info!(target: "frontbox::turn", "Served ball gone before the turn went active, serving again");
          self.serve_ball(ctx);
        }
      }
      Phase::Active { deciding_drain } => {
        if let Some(BallsExitedPlay { count, in_play }) = event.downcast_ref::<BallsExitedPlay>() {
          self.drained(*count, *in_play, deciding_drain, ctx);
        } else if let Some(done) = event.downcast_ref::<RoutineCompleted<BallDraining>>() {
          self.drain_decided(done, ctx);
        } else if event.is::<CheckBallsInPlay>() {
          self.check_balls_in_play(deciding_drain, ctx);
        } else if let Some(BallSearchFailed { in_play: 0, .. }) =
          event.downcast_ref::<BallSearchFailed>()
          && !deciding_drain
        {
          self.replace_lost_ball(ctx);
        }
      }
      // drains while the turn is ending (balls rolling down after a tilt) start no BallDraining: they can't be saved
      Phase::Ending {
        reason,
        routine_completed: false,
      } => {
        if event.is::<RoutineCompleted<TurnEnding>>() {
          self.turn_ending_completed(reason, ctx);
        }
      }
      Phase::Ending {
        reason,
        routine_completed: true,
      } => {
        if is_last_ball_gone(event) {
          self.complete(reason, ctx);
        }
      }
    }
  }
}

/// Who a turn is for. `TurnSystem` copies it into the routines and events of the turn, and doesn't read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
  /// The player who is up
  pub player: u8,
  /// The team they play for
  pub team: u8,
  /// How many turns they've completed, so 0 for their first
  pub number: u8,
  pub reason: TurnStartReason,
}

/// Where a turn is at
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
  /// No turn is in progress: none has started, or the last one completed or was aborted
  Idle,
  /// `TurnStarting` runs, then the ball is served and waited for. Until it's served, nothing can make the turn active.
  Starting { served: bool },
  /// A ball is in play, and a `BallDraining` routine may be running
  Active { deciding_drain: bool },
  /// `TurnEnding` runs. Once it has completed, the turn is over when no ball is left in play.
  Ending {
    reason: TurnEndReason,
    routine_completed: bool,
  },
}

/// No ball is left in play: the last one drained, or was lost
pub(crate) fn is_last_ball_gone(event: &dyn Event) -> bool {
  matches!(
    event.downcast_ref::<BallsExitedPlay>(),
    Some(BallsExitedPlay { in_play: 0, .. })
  ) || matches!(
    event.downcast_ref::<BallSearchFailed>(),
    Some(BallSearchFailed { in_play: 0, .. })
  )
}

// -- Signals --

#[derive(serde::Serialize, Event)]
struct CheckBallsInPlay;

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ball_management::LaunchMethod;
  use crate::game_management::fake_balls::FakeBalls;

  const TURN: Turn = Turn {
    player: 0,
    team: 0,
    number: 0,
    reason: TurnStartReason::Ordered,
  };

  fn done<E: Event>(routine: E, completion: RoutineCompletion) -> RoutineCompleted<E> {
    RoutineCompleted {
      routine,
      completion,
    }
  }

  fn draining(count: u8, in_play: u8) -> BallDraining {
    BallDraining {
      player: 0,
      team: 0,
      turn: 0,
      count,
      in_play,
    }
  }

  struct Fixture {
    turn: TurnSystem,
    ctx: TestContext,
    balls: FakeBalls,
  }

  impl Fixture {
    /// A turn with `TurnStarting` running
    fn started() -> Self {
      let mut ctx = TestContext::default();
      let balls = FakeBalls::default();
      ctx.insert_system(balls.clone());
      let mut turn = TurnSystem::new(SwitchQ::names([]));
      turn.on_spawn(&ctx.sys_ctx());
      turn.start(TURN, &ctx.svc_ctx());
      Self { turn, ctx, balls }
    }

    /// A turn with its ball served, but not yet in play
    fn served() -> Self {
      let mut f = Self::started();
      f.event(done(
        TurnStarting {
          player: 0,
          team: 0,
          turn: 0,
          reason: TurnStartReason::Ordered,
        },
        RoutineCompletion::AllSteps,
      ));
      f
    }

    /// A turn with its ball in play
    fn playing() -> Self {
      let mut f = Self::served();
      f.event(BallEnteredPlay {
        method: LaunchMethod::Manual,
        in_play: 1,
      });
      f.ctx.routines_started();
      f
    }

    fn event(&mut self, event: impl Event) {
      let ctx = self.ctx.svc_ctx().for_system(self.turn.handle);
      self.turn.on_event(&event, &ctx);
    }

    fn drain(&mut self, count: u8, in_play: u8) {
      self.event(BallsExitedPlay { count, in_play });
    }

    fn complete_turn_ending(&mut self, reason: TurnEndReason) {
      self.event(done(
        TurnEnding {
          player: 0,
          team: 0,
          turn: 0,
          reason,
        },
        RoutineCompletion::AllSteps,
      ));
    }

    /// The `in_play` of the `BallDraining` routines started since the last check
    fn drainings(&mut self) -> Vec<u8> {
      self
        .ctx
        .routines_started()
        .iter()
        .filter_map(|routine| routine.downcast_ref::<BallDraining>().map(|d| d.in_play))
        .collect()
    }

    /// The reasons of the `TurnEnding` routines started since the last check
    fn turn_endings(&mut self) -> Vec<TurnEndReason> {
      self
        .ctx
        .routines_started()
        .iter()
        .filter_map(|routine| routine.downcast_ref::<TurnEnding>())
        .map(|t| t.reason)
        .collect()
    }

    /// The reasons of the `TurnCompleted` events emitted since the last check
    fn completions(&mut self) -> Vec<TurnEndReason> {
      self
        .ctx
        .events_emitted()
        .iter()
        .filter_map(|e| e.event.downcast_ref::<TurnCompleted>())
        .map(|e| e.reason)
        .collect()
    }
  }

  #[test]
  fn starting_a_turn_starts_turn_starting_for_who_is_up() {
    let mut ctx = TestContext::default();
    let mut turn = TurnSystem::new(SwitchQ::names([]));
    turn.start(
      Turn {
        player: 1,
        team: 1,
        number: 2,
        reason: TurnStartReason::ExtraBall,
      },
      &ctx.svc_ctx(),
    );

    let started: Vec<_> = ctx
      .routines_started()
      .iter()
      .filter_map(|routine| routine.downcast_ref::<TurnStarting>())
      .map(|t| (t.player, t.team, t.turn, t.reason))
      .collect();
    assert_eq!(started, vec![(1, 1, 2, TurnStartReason::ExtraBall)]);
    assert_eq!(turn.phase, Phase::Starting { served: false });
  }

  #[test]
  fn the_ball_is_served_once_turn_starting_completes() {
    let f = Fixture::served();
    assert_eq!(f.turn.phase, Phase::Starting { served: true });
    assert!(f.turn.is_playing());
  }

  #[test]
  fn the_turn_goes_active_when_the_served_ball_enters_play() {
    let mut f = Fixture::served();
    f.event(BallEnteredPlay {
      method: LaunchMethod::Manual,
      in_play: 1,
    });

    assert_eq!(
      f.turn.phase,
      Phase::Active {
        deciding_drain: false
      }
    );
    let active = f
      .ctx
      .events_emitted()
      .iter()
      .filter(|e| e.event.is::<TurnActive>())
      .count();
    assert_eq!(active, 1);
  }

  #[test]
  fn a_served_ball_gone_before_the_turn_goes_active_is_served_again() {
    let mut f = Fixture::served();
    f.drain(1, 0);
    assert_eq!(f.turn.phase, Phase::Starting { served: true });
    assert!(f.drainings().is_empty(), "the turn hasn't begun");
  }

  #[test]
  fn a_drain_that_stands_with_no_ball_left_ends_the_turn() {
    let mut f = Fixture::playing();
    f.drain(1, 0);
    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));
    assert_eq!(f.turn_endings(), vec![TurnEndReason::Drained]);

    f.complete_turn_ending(TurnEndReason::Drained);
    assert_eq!(f.completions(), vec![TurnEndReason::Drained]);
    assert_eq!(f.turn.phase, Phase::Idle);
  }

  #[test]
  fn a_drain_that_is_saved_keeps_the_turn_going() {
    let mut f = Fixture::playing();
    f.drain(1, 0);
    f.event(done(draining(1, 0), RoutineCompletion::Halted));

    assert_eq!(
      f.turn.phase,
      Phase::Active {
        deciding_drain: false
      }
    );
    assert!(f.turn_endings().is_empty());
  }

  #[test]
  fn a_drain_while_another_is_being_decided_waits_its_turn() {
    let mut f = Fixture::playing();
    f.drain(1, 1);
    f.drain(1, 0);
    assert_eq!(f.drainings(), vec![1], "the second drain waits");

    f.event(done(draining(1, 1), RoutineCompletion::Halted));
    assert_eq!(f.drainings(), vec![0]);

    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));
    assert!(matches!(f.turn.phase, Phase::Ending { .. }));
  }

  #[test]
  fn a_queued_drain_does_not_end_the_turn_once_a_save_has_put_a_ball_back() {
    let mut f = Fixture::playing();
    f.drain(1, 1);
    f.drain(1, 0);

    // the first drain is saved, and its replacement makes it into play before the second is decided
    f.event(done(draining(1, 1), RoutineCompletion::Halted));
    f.balls.set_in_play(1);
    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));

    assert!(matches!(f.turn.phase, Phase::Active { .. }));
    assert!(f.turn_endings().is_empty());
  }

  #[test]
  fn a_drain_does_not_end_the_turn_while_a_ball_is_on_its_way_into_play() {
    let mut f = Fixture::playing();
    f.drain(1, 0);

    // e.g. multiball balls requested but not yet out of the trough
    f.balls.set_ejects_pending(true);
    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));

    assert!(matches!(f.turn.phase, Phase::Active { .. }));
    assert!(f.turn_endings().is_empty());
  }

  #[test]
  fn no_ball_in_play_on_two_checks_in_a_row_is_treated_as_a_drain() {
    let mut f = Fixture::playing();
    f.event(CheckBallsInPlay);
    assert!(f.drainings().is_empty(), "one check isn't enough");

    f.event(CheckBallsInPlay);
    assert_eq!(f.drainings(), vec![0]);
  }

  #[test]
  fn ending_the_turn_from_outside_starts_turn_ending_at_once() {
    let mut f = Fixture::playing();
    f.balls.set_in_play(1);
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());

    assert!(!f.turn.is_playing());
    assert_eq!(f.turn_endings(), vec![TurnEndReason::Tilted]);
  }

  #[test]
  fn a_turn_can_be_ended_once_its_ball_is_served() {
    let mut f = Fixture::served();
    f.ctx.routines_started();
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());
    assert_eq!(f.turn_endings(), vec![TurnEndReason::Tilted]);
  }

  #[test]
  fn ending_a_turn_before_its_ball_is_served_is_ignored() {
    let mut f = Fixture::started();
    f.ctx.routines_started();
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());

    assert_eq!(f.turn.phase, Phase::Starting { served: false });
    assert!(f.turn_endings().is_empty());
  }

  #[test]
  fn ending_a_turn_twice_starts_turn_ending_once() {
    let mut f = Fixture::playing();
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());
    assert_eq!(f.turn_endings().len(), 1);
  }

  #[test]
  fn drains_after_the_turn_is_ended_cannot_be_saved() {
    let mut f = Fixture::playing();
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());
    f.ctx.routines_started();

    f.drain(1, 0);
    assert!(f.ctx.routines_started().is_empty(), "no BallDraining");
  }

  #[test]
  fn a_drain_being_decided_when_the_turn_is_ended_is_ignored() {
    let mut f = Fixture::playing();
    f.drain(1, 0);
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());
    f.ctx.routines_started();

    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));
    assert!(f.turn_endings().is_empty(), "the turn is already ending");
  }

  #[test]
  fn the_turn_completes_once_the_balls_left_after_it_was_ended_drain() {
    let mut f = Fixture::playing();
    f.balls.set_in_play(2);
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());

    f.complete_turn_ending(TurnEndReason::Tilted);
    assert!(f.completions().is_empty(), "balls are still rolling down");

    f.balls.set_in_play(1);
    f.drain(1, 1);
    assert!(f.completions().is_empty());

    f.balls.set_in_play(0);
    f.drain(1, 0);
    assert_eq!(f.completions(), vec![TurnEndReason::Tilted]);
  }

  #[test]
  fn a_ball_released_during_turn_ending_is_waited_for() {
    let mut f = Fixture::playing();
    f.drain(1, 0);
    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));

    // a mode holding a ball lets it go as the turn ends
    f.balls.set_in_play(1);
    f.complete_turn_ending(TurnEndReason::Drained);
    assert!(f.completions().is_empty());

    f.balls.set_in_play(0);
    f.drain(1, 0);
    assert_eq!(f.completions(), vec![TurnEndReason::Drained]);
  }

  #[test]
  fn drains_before_turn_ending_completes_do_not_complete_the_turn() {
    let mut f = Fixture::playing();
    f.balls.set_in_play(1);
    f.turn.end(TurnEndReason::Tilted, &f.ctx.svc_ctx());

    f.balls.set_in_play(0);
    f.drain(1, 0);
    assert!(f.completions().is_empty(), "TurnEnding is still running");

    f.complete_turn_ending(TurnEndReason::Tilted);
    assert_eq!(f.completions(), vec![TurnEndReason::Tilted]);
  }

  #[test]
  fn an_aborted_turn_starts_no_routine_and_never_completes() {
    let mut f = Fixture::playing();
    f.turn.abort(&f.ctx.svc_ctx());
    assert!(!f.turn.is_playing());

    f.drain(1, 0);
    assert!(f.ctx.routines_started().is_empty(), "no BallDraining");
    f.complete_turn_ending(TurnEndReason::Drained);
    assert!(f.completions().is_empty());
  }

  #[test]
  fn turn_phase_follows_the_turn_and_stays_ending_until_cleared() {
    // a state is only kept for a system the context knows of
    struct Owner;
    impl System for Owner {}
    let mut f = Fixture::started();
    f.turn.handle = f.ctx.insert_system(Owner);

    f.turn.start(TURN, &f.ctx.svc_ctx());
    f.ctx.apply_states();
    assert!(f.ctx.sys_ctx().states.is(TurnPhase::Starting));

    f.event(done(
      TurnStarting {
        player: 0,
        team: 0,
        turn: 0,
        reason: TurnStartReason::Ordered,
      },
      RoutineCompletion::AllSteps,
    ));

    f.event(BallEnteredPlay {
      method: LaunchMethod::Manual,
      in_play: 1,
    });
    f.ctx.apply_states();
    assert!(f.ctx.sys_ctx().states.is(TurnPhase::Active));

    f.drain(1, 0);
    f.event(done(draining(1, 0), RoutineCompletion::AllSteps));
    f.complete_turn_ending(TurnEndReason::Drained);
    f.ctx.apply_states();
    assert!(
      f.ctx.sys_ctx().states.is(TurnPhase::Ending),
      "between turns"
    );

    f.turn.clear(&f.ctx.svc_ctx());
    f.ctx.apply_states();
    assert!(f.ctx.sys_ctx().states.is(TurnPhase::None));
  }
}
