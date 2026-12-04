use std::collections::VecDeque;

use frontbox_core::prelude::*;

use crate::ball_management::{
  BallEnteredPlay, BallManagerExt, BallSearchFailed, BallSearching, BallsExitedPlay,
  BallsHeldChanged, MaxBallsInPlayChanged,
};
use crate::{CoinDoor, GamePhase, configs, metrics};

/// Rounds of `BallSearching` run before giving up
const SEARCH_ROUNDS: u8 = 3;
/// Pause after each round, for a ball knocked loose to show up
const ROUND_PAUSE: Duration = Duration::from_secs(5);
/// Time between coils firing during a search, from one participant or coil to the next, so no two fire at once
const COIL_INTERVAL: Duration = Duration::from_millis(250);

/// Searches for a stuck ball. Once a ball is in play and none of `playfield_switches` (e.g.
/// `SwitchQ::tag::<BallActivity>()`) has been hit for `configs::BALL_SEARCH_DELAY`, it runs the `BallSearching` routine,
/// up to 3 rounds with a pause after each. A ball showing up (a playfield switch hit, a drain, or a launch) ends
/// the search. If none has by the end of the last round's pause, it gives up with `BallSearchFailed`, taking one ball
/// out of the count as lost. The delay then starts over, so another ball still in play is searched for in turn.
///
/// The delay goes round while no ball is loose. A ball that comes loose partway through one (out of the trough, or off
/// the plunge lane) is given a whole delay before a search starts.
///
/// A ball taken out of the count some other way ends the search too, as the ball it was looking for is no longer
/// expected: the count being established for a new game (`establish_ball_count`), or a lock taking the ball. Otherwise
/// a search begun for a ball left out after one game would give up during the next, and take one of its balls out of
/// the count as well.
///
/// Each round runs the routine, then fires the `coils` (e.g. pop bumpers and slingshots, which have nothing to decide)
/// one at a time in driver order. Ending the search cancels the round in progress, so no more coils fire.
///
/// A playfield switch hit while a round is firing coils, up to `COIL_INTERVAL` after the last one, doesn't end the
/// search: the coils hit switches themselves (a kicker through a scoop's opto, a pop's skirt). A ball knocked loose
/// shows up in the pause after the round, or drains.
///
/// There's no search while a ball waits in the plunge lane for the player, while every ball not in the trough is held
/// (`set_balls_held`), or while one of the `hold_switches` is closed (the player cradling the ball on a flipper).
/// Releasing a hold switch, or a holder releasing its ball, starts the delay over.
///
/// It's inactive while the coin door is open (`CoinDoor`), as an operator may have a hand on the playfield, and while
/// the game is paused (`GamePhase::Paused`). Going inactive ends a search, and the delay starts over when it's active
/// again. Add it at the root, where the routine's participants are.
pub struct BallSearchSystem {
  playfield_switches: SwitchQ,
  hold_switches: Option<SwitchQ>,
  coils: Option<DriverQ>,
  /// Coils still to fire in the current round
  coils_to_fire: VecDeque<&'static str>,
  delay_timer: Option<u64>,
  /// A ball was loose when the delay started. One that came loose since hasn't been loose for the whole delay.
  loose_at_delay_start: bool,
  round_timer: Option<u64>,
  /// The `BallSearching` routine of the current round, while it runs
  routine_id: Option<u64>,
  /// Fires the next of `coils_to_fire`
  coil_timer: Option<u64>,
  /// Rounds run in the current search, 0 when not searching
  rounds: u8,
}

impl BallSearchSystem {
  pub fn new(playfield_switches: SwitchQ) -> Self {
    Self {
      playfield_switches,
      hold_switches: None,
      coils: None,
      coils_to_fire: VecDeque::new(),
      delay_timer: None,
      loose_at_delay_start: false,
      round_timer: None,
      routine_id: None,
      coil_timer: None,
      rounds: 0,
    }
  }

  /// Switches the player holds to keep the ball, such as the flipper buttons. No search starts while any is closed.
  pub fn hold_switches(mut self, switches: SwitchQ) -> Self {
    self.hold_switches = Some(switches);
    self
  }

  /// Coils to fire after the routine in each round. To leave out lamps on low-voltage drivers, narrow the query with
  /// [`DriverQ::voltage`], e.g. `DriverQ::tag::<Playfield>().and(DriverQ::voltage(DriverVoltage::High))`.
  pub fn coils(mut self, coils: DriverQ) -> Self {
    self.coils = Some(coils);
    self
  }

  /// True while searching, including the pause after each round
  pub fn is_searching(&self) -> bool {
    self.rounds > 0
  }

  fn restart_delay(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.delay_timer.take());
    // started over by something a ball did, so one is loose (or will be by the time the delay runs out)
    self.loose_at_delay_start = true;
    let delay = ctx.config.get(&configs::BALL_SEARCH_DELAY);
    self.delay_timer = Some(ctx.timers.start(SearchDelayElapsed, delay.once()));
  }

  /// Firing coils: in the routine, between coils, or waiting out the last one
  fn is_firing(&self) -> bool {
    self.routine_id.is_some() || self.coil_timer.is_some()
  }

  fn ball_seen(&mut self, ctx: &SystemContext) {
    if self.is_searching() {
      log::info!(target: "frontbox::ball_management::ball_search", "Ball found, ending the search");
      self.stop_search(ctx);
    }
    self.restart_delay(ctx);
  }

  /// Also stops the round in progress, wherever it's at: in the routine, or firing coils
  fn stop_search(&mut self, ctx: &SystemContext) {
    self.rounds = 0;
    ctx.timers.cancel(self.round_timer.take());
    ctx.routines.cancel(self.routine_id.take());
    ctx.timers.cancel(self.coil_timer.take());
    self.coils_to_fire.clear();
  }

  /// A ball is loose somewhere: in play, not held, and not waiting in the plunge lane
  fn has_loose_ball(&self, ctx: &SystemContext) -> bool {
    ctx.ball_manager().is_some_and(|ball_manager| {
      ball_manager.balls_in_play(ctx.into()) > ball_manager.balls_held()
        && !ball_manager.is_ball_in_plunge_lane(ctx.into())
    })
  }

  /// One of the `hold_switches` is closed
  fn is_ball_held(&self, ctx: &SystemContext) -> bool {
    self.hold_switches.as_ref().is_some_and(|switches| {
      ctx
        .switches
        .query_iter(switches)
        .any(|switch| ctx.switches.is_closed_by_id(switch.id).unwrap_or(false))
    })
  }

  fn on_delay_elapsed(&mut self, ctx: &SystemContext) {
    self.delay_timer = None;
    // the delay was started over mid-search (e.g. a hold switch released), and starts again once the search ends
    if self.is_searching() {
      return;
    }
    // the delay goes round while no ball is loose, so one that came loose partway through (out of the trough, or off
    // the plunge lane) is given a whole delay of its own
    let loose = self.has_loose_ball(ctx) && !self.is_ball_held(ctx);
    if !loose || !self.loose_at_delay_start {
      self.restart_delay(ctx);
      self.loose_at_delay_start = loose;
      return;
    }
    log::info!(target: "frontbox::ball_management::ball_search", "No switch hit with a ball in play, starting a ball search");
    ctx.metrics.inc(&metrics::BALL_SEARCHES);
    self.start_round(ctx);
  }

  fn start_round(&mut self, ctx: &SystemContext) {
    self.rounds += 1;
    self.routine_id = Some(
      ctx
        .routines
        .new(BallSearching { round: self.rounds })
        .interval(COIL_INTERVAL)
        .start(),
    );
  }

  fn on_routine_completed(&mut self, ctx: &SystemContext) {
    self.routine_id = None;
    let mut coils: Vec<&Driver> = self
      .coils
      .as_ref()
      .map_or_else(Vec::new, |coils| coils.query_iter(ctx.into()).collect());
    coils.sort_by_key(|driver| driver.id);
    self.coils_to_fire = coils.into_iter().map(|driver| driver.name).collect();
    // the routine's last participant may have just fired
    self.coil_timer = Some(ctx.timers.start(NextCoilDue, COIL_INTERVAL.once()));
  }

  /// Fire the next coil and wait out the interval after it, or complete the round once the last one's interval is over
  fn on_next_coil_due(&mut self, ctx: &SystemContext) {
    self.coil_timer = None;
    match self.coils_to_fire.pop_front() {
      Some(coil) => {
        ctx.drivers.activate(coil, ActivationMode::Tap);
        self.coil_timer = Some(ctx.timers.start(NextCoilDue, COIL_INTERVAL.once()));
      }
      None => self.on_round_completed(ctx),
    }
  }

  fn on_round_completed(&mut self, ctx: &SystemContext) {
    if self.is_searching() {
      self.round_timer = Some(ctx.timers.start(RoundPauseElapsed, ROUND_PAUSE.once()));
    }
  }

  fn on_round_pause_elapsed(&mut self, ctx: &SystemContext) {
    self.round_timer = None;
    if !self.has_loose_ball(ctx) {
      // e.g. the ball was held, or rolled into the plunge lane, without a playfield switch seeing it
      self.stop_search(ctx);
      self.restart_delay(ctx);
    } else if self.rounds < SEARCH_ROUNDS {
      self.start_round(ctx);
    } else {
      self.give_up(ctx);
    }
  }

  fn give_up(&mut self, ctx: &SystemContext) {
    log::warn!(target: "frontbox::ball_management::ball_search", "Ball search gave up after {} rounds", self.rounds);
    let in_play = ctx.ball_manager().map_or(0, |mut ball_manager| {
      ball_manager.remove_missing_ball(ctx.into());
      ball_manager.balls_in_play(ctx.into())
    });
    ctx.emit(BallSearchFailed {
      rounds: self.rounds,
      in_play,
    });
    self.stop_search(ctx);
    // another ball may still be stuck (e.g. two wedged together)
    self.restart_delay(ctx);
  }
}

impl System for BallSearchSystem {
  fn description() -> Option<&'static str> {
    Some(
      "Fires coils to knock a stuck ball loose, when no playfield switch has been hit for a while",
    )
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.is(CoinDoor::Closed) && !ctx.states.is(GamePhase::Paused)
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.restart_delay(ctx);
    // no ball has done anything yet
    self.loose_at_delay_start = false;
  }

  fn on_deactivate(&mut self, ctx: &SystemContext) {
    self.stop_search(ctx);
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.restart_delay(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(event) = event.downcast_ref::<SwitchClosed>()
      && self.playfield_switches.matches(&event.switch)
    {
      // likely one of the search's own coils
      if !self.is_firing() {
        self.ball_seen(ctx);
      }
    } else if let Some(event) = event.downcast_ref::<SwitchOpened>()
      && self
        .hold_switches
        .as_ref()
        .is_some_and(|switches| switches.matches(&event.switch))
    {
      self.restart_delay(ctx);
    } else if event.is::<BallsExitedPlay>() || event.is::<BallEnteredPlay>() {
      self.ball_seen(ctx);
    } else if let Some(BallsHeldChanged { delta: ..0, .. }) =
      event.downcast_ref::<BallsHeldChanged>()
    {
      // a holder released its ball, which hasn't had the chance to hit a switch yet
      self.restart_delay(ctx);
    } else if let Some(MaxBallsInPlayChanged { delta: 1.., .. }) =
      event.downcast_ref::<MaxBallsInPlayChanged>()
    {
      // a lock released its ball, or one that wasn't counted turned up, which may not have hit a switch yet
      self.restart_delay(ctx);
    } else if let Some(MaxBallsInPlayChanged { delta: ..0, .. }) =
      event.downcast_ref::<MaxBallsInPlayChanged>()
    {
      // a ball was taken out of the count (a new game established it, a lock took one, or this search gave up on
      // it), so it isn't the one being looked for any more
      if self.is_searching() {
        log::info!(target: "frontbox::ball_management::ball_search", "A ball was taken out of the count, ending the search");
        self.stop_search(ctx);
      }
      self.restart_delay(ctx);
    } else if event.is::<SearchDelayElapsed>() {
      self.on_delay_elapsed(ctx);
    } else if event.is::<RoundPauseElapsed>() {
      self.on_round_pause_elapsed(ctx);
    } else if event.is::<NextCoilDue>() {
      self.on_next_coil_due(ctx);
    } else if let Some(completed) = event.downcast_ref::<RoutineCompleted<BallSearching>>()
      && completed.completion != RoutineCompletion::Cancelled
    {
      self.on_routine_completed(ctx);
    }
  }
}

// -- Signals --

#[derive(serde::Serialize, Event)]
struct SearchDelayElapsed;

#[derive(serde::Serialize, Event)]
struct RoundPauseElapsed;

#[derive(serde::Serialize, Event)]
struct NextCoilDue;
