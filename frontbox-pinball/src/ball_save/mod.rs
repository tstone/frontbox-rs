mod ball_save_ext;
pub use ball_save_ext::*;

use std::collections::HashMap;

use frontbox_core::prelude::*;
use frontbox_scene::{PlayableScene, ScenePlayer};

use crate::ball_management::{BallManagerExt, Launch};
use crate::{BallDraining, TurnActive, TurnPhase, TurnStarting, configs, metrics};

/// Saves balls that drain while a ball save is active, by relaunching them as though the drain never happened.
///
/// ## Per player
/// Ball save belongs in the team's `Group` (the game manager's team systems), not at the top level. It is only
/// active while that player's turn is beginning or active. When the turn ends it deactivates, which clears every
/// request, so nothing carries over to the next turn. Ball management, by contrast, is global.
///
/// ## Requests
/// Other systems don't turn ball save on and off; they place a request, much like declaring light colors. Ball save is active
/// while any request is.
/// - Each system has at most one request. A new one replaces that system's previous one.
/// - Requests from different systems overlap: a timed request runs to its own deadline and never shortens another.
/// - A system's request is cleared if that system is despawned.
///
/// Requests are usually made through `BallSaveExt` on `SystemContext`, which passes the system id automatically:
///
/// ```rust,ignore
/// // for a while
/// ctx.request_ball_save(Duration::from_secs(12));
///
/// // or, for as long as the system wants
/// ctx.request_ball_save_until_released();
/// ctx.release_ball_save();
/// ```
///
/// A multiball usually wants the save timed from when its balls are in play rather than when they were asked for, as
/// launching them takes a while. Save until released, then time it once its eject completes:
///
/// ```rust,ignore
/// self.eject_id = ctx.eject_balls(2, Launch::Auto);
/// ctx.request_ball_save_until_released();
///
/// // in on_event
/// if let Some(done) = event.downcast_ref::<EjectCompleted>()
///   && Some(done.id) == self.eject_id
/// {
///   ctx.request_ball_save(Duration::from_secs(12));
/// }
/// ```
///
/// ## Turn start
/// Each turn starts with no requests (`TurnStarting`), then one lasting the `BALL_SAVE_TIME` operator config (0 for
/// off), made once the ball enters play.
///
/// ## Pausing
/// It's inactive while the game is paused (`TurnPhase::Paused`). Its requests are kept and their time doesn't run, so
/// a save picks up where it was.
///
/// ## Saving
/// Ball save is a participant in the `BallDraining` routine, which the game manager runs for each drain. While active,
/// it saves every drain: it relaunches the balls, emits `BallSaved`, and halts the routine, so the drain doesn't stand
/// and later participants (an extra ball, say) don't take a step. Otherwise it completes its step and lets the drain
/// go on to them.
///
/// After the last request ends, a grace period keeps saving a little longer (a ball already heading for the outlane as
/// the save ends). The scene stops when the requests end, not after the grace period.
///
/// ## Early drains
/// Given [`early_drain_switches`](Self::early_drain_switches), such as the outlanes, a ball that rolls over one while
/// it's saving is saved there and then: a new ball is put into play while the old one is still on its way to the
/// trough, and `BallSaved` is emitted. When the old ball's drain comes, it's already been saved, so ball save halts
/// the routine without putting in another, even if the save has ended since. A ball that comes back out instead, so
/// that no drain comes within [`EARLY_DRAIN_WAIT`], isn't waited for any longer: both balls stay in play. Until then,
/// the same switch closing again is the same ball, and isn't saved twice.
///
/// ## Setup
/// ```rust,ignore
/// // in the game's team systems
/// BallSaveSystem::new()
///   .grace_period(Duration::from_secs(2))
///   .early_drain_switches(SwitchQ::names(["left_outlane", "right_outlane"]))
///   .scene(ball_save_scene)
///
/// app.routine::<BallDraining>(routine![BallSaveSystem]);
/// ```
#[derive(Clone)]
pub struct BallSaveSystem {
  handle: SystemHandle,
  scene: Option<ScenePlayer>,
  scene_playing: bool,
  /// Time remaining per requesting system, or `None` for until released
  requests: HashMap<u64, Option<Duration>>,
  grace_period: Duration,
  grace_remaining: Duration,
  /// Whether drains were being saved as of the last update, to log when that changes
  was_saving: bool,
  /// Switches a ball rolls over on its way to draining, which it's saved at
  early_drain_switches: Option<SwitchQ>,
  /// Balls saved at an early drain switch whose drain hasn't come yet: the switch, and how much longer it's waited for
  early_saved: Vec<(&'static str, Duration)>,
}

/// How long a ball saved at an early drain switch is waited for in the trough, as its drain was already saved
pub const EARLY_DRAIN_WAIT: Duration = Duration::from_secs(5);

impl BallSaveSystem {
  pub fn new() -> Self {
    Self {
      handle: SystemHandle::default(),
      grace_period: Duration::from_secs(2),
      scene: None,
      scene_playing: false,
      requests: HashMap::new(),
      grace_remaining: Duration::ZERO,
      was_saving: false,
      early_drain_switches: None,
      early_saved: Vec::new(),
    }
  }

  /// Switches a ball rolls over on its way to draining, such as the outlanes. While it's saving, a ball that closes one
  /// is saved there, without waiting for it to reach the trough.
  pub fn early_drain_switches(mut self, switches: impl Into<SwitchQ>) -> Self {
    self.early_drain_switches = Some(switches.into());
    self
  }

  /// How long saving continues after the last request ends
  pub fn grace_period(mut self, grace_period: Duration) -> Self {
    self.grace_period = grace_period;
    self
  }

  /// A scene to play while there are requests
  pub fn scene(mut self, scene: impl Into<PlayableScene>) -> Self {
    self.scene = Some(ScenePlayer::new(scene));
    self
  }

  /// Save balls for `duration`, replacing any request already made by `system_id`
  pub fn request(&mut self, system_id: u64, duration: Duration, ctx: &ServiceContext) {
    self.set_request(system_id, Some(duration), &ctx.for_system(self.handle));
  }

  /// Save balls until `release` is called, replacing any request already made by `system_id`
  pub fn request_until_released(&mut self, system_id: u64, ctx: &ServiceContext) {
    self.set_request(system_id, None, &ctx.for_system(self.handle));
  }

  /// Remove the request made by `system_id`, if any. Other systems' requests are unaffected.
  pub fn release(&mut self, system_id: u64, ctx: &ServiceContext) {
    self.remove_request(system_id, &ctx.for_system(self.handle));
  }

  /// True while drains are being saved, including the grace period
  pub fn is_saving(&self) -> bool {
    !self.requests.is_empty() || self.grace_remaining > Duration::ZERO
  }

  fn set_request(&mut self, system_id: u64, remaining: Option<Duration>, ctx: &SystemContext) {
    self.requests.insert(system_id, remaining);
    self.grace_remaining = Duration::ZERO;
    self.update(ctx);
  }

  fn remove_request(&mut self, system_id: u64, ctx: &SystemContext) {
    if self.requests.remove(&system_id).is_some() && self.requests.is_empty() {
      self.grace_remaining = self.grace_period;
    }
    self.update(ctx);
  }

  fn clear(&mut self, ctx: &SystemContext) {
    self.requests.clear();
    self.early_saved.clear();
    self.grace_remaining = Duration::ZERO;
    self.update(ctx);
  }

  /// A ball rolled over the early drain switch `switch`: while saving, put another into play now, and wait for its drain
  fn on_early_drain(&mut self, switch: &'static str, ctx: &SystemContext) {
    if !self.is_saving() || self.early_saved.iter().any(|(saved, _)| *saved == switch) {
      return;
    }
    let Some(mut ball_manager) = ctx.ball_manager() else {
      log::error!(target: "frontbox::ball_save", "No ball management to relaunch a ball saved at {switch}");
      return;
    };
    log::info!(target: "frontbox::ball_save", "Saving a ball at {switch}, before it drains");
    ball_manager.eject_many(1, Launch::Auto, ctx.into());
    ctx.metrics.add(&metrics::BALL_SAVES, 1);
    ctx.emit(BallSaved { count: 1 });
    self.early_saved.push((switch, EARLY_DRAIN_WAIT));
  }

  /// Bring the scene in line with the current requests
  fn update(&mut self, ctx: &SystemContext) {
    let requested = !self.requests.is_empty();
    if requested != self.scene_playing {
      self.scene_playing = requested;
      if let Some(scene) = self.scene.as_mut() {
        if requested {
          scene.start(ctx);
        } else {
          scene.stop(ctx);
        }
      }
    }

    let saving = self.is_saving();
    if saving != self.was_saving {
      self.was_saving = saving;
      if saving {
        log::info!(target: "frontbox::ball_save", "Ball save started");
      } else {
        log::info!(target: "frontbox::ball_save", "Ball save ended");
      }
    }
  }
}

impl System for BallSaveSystem {
  fn description() -> Option<&'static str> {
    Some("Gives the player back a ball that drains while ball save is on")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.is_any(&[TurnPhase::Starting, TurnPhase::Active])
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<RoutineStarted<TurnStarting>>() {
      // not when it goes inactive, which a pause does too
      self.clear(ctx);
    } else if event.is::<TurnActive>() {
      let duration = ctx.config.get(&configs::BALL_SAVE_TIME);
      if !duration.is_zero() {
        self.set_request(self.handle.id(), Some(duration), ctx);
      }
    } else if let Some(SystemDespawned { id, .. }) = event.downcast_ref::<SystemDespawned>() {
      self.remove_request(*id, ctx);
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>()
      && self
        .early_drain_switches
        .as_ref()
        .is_some_and(|switches| switches.matches(switch))
    {
      self.on_early_drain(switch.name, ctx);
    }
  }

  fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
    let Some(BallDraining { count, .. }) = routine.downcast_ref::<BallDraining>() else {
      return;
    };
    // balls saved on their way here
    let saved_early = (*count as usize).min(self.early_saved.len());
    self.early_saved.drain(..saved_early);
    let count = &(*count - saved_early as u8);
    if saved_early > 0 && *count == 0 {
      log::info!(target: "frontbox::ball_save", "{saved_early} ball(s) drained that were saved on the way");
      ctx.routines.halt::<BallDraining>();
      return;
    }
    if !self.is_saving() {
      ctx.routines.complete_step::<BallDraining>();
      return;
    }
    let Some(mut ball_manager) = ctx.ball_manager() else {
      log::error!(target: "frontbox::ball_save", "No ball management to relaunch the saved ball(s); letting the drain stand");
      ctx.routines.complete_step::<BallDraining>();
      return;
    };

    log::info!(target: "frontbox::ball_save", "Saving {} ball(s)", count);
    ball_manager.eject_many(*count, Launch::Auto, ctx.into());
    ctx.metrics.add(&metrics::BALL_SAVES, *count as u64);
    ctx.emit(BallSaved { count: *count });
    ctx.routines.halt::<BallDraining>();
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    // a ball saved at an early drain switch that hasn't drained came back out, and is in play with the one served
    self.early_saved.retain_mut(|(_, waiting)| {
      *waiting = waiting.saturating_sub(delta);
      !waiting.is_zero()
    });

    // A grace period started by a request expiring this tick starts counting next tick
    let in_grace = self.requests.is_empty() && self.grace_remaining > Duration::ZERO;

    let expired: Vec<u64> = self
      .requests
      .iter_mut()
      .filter_map(|(id, remaining)| {
        let remaining = remaining.as_mut()?;
        *remaining = remaining.saturating_sub(delta);
        (remaining.is_zero()).then_some(*id)
      })
      .collect();
    for id in expired {
      self.remove_request(id, ctx);
    }

    if in_grace {
      self.grace_remaining = self.grace_remaining.saturating_sub(delta);
      if self.grace_remaining.is_zero() {
        self.update(ctx);
      }
    }
  }
}

/// Emitted when a ball save relaunches drained balls
#[derive(serde::Serialize, Event)]
pub struct BallSaved {
  pub count: u8,
}

#[cfg(test)]
mod tests {
  use std::sync::{Arc, Mutex};

  use super::*;
  use crate::ball_management::BallManager;

  const A: u64 = 1;
  const B: u64 = 2;

  /// Records ejects, standing in for real ball management
  #[derive(Clone, Default)]
  struct FakeBallManager {
    ejects: Arc<Mutex<Vec<(u8, Launch)>>>,
  }

  impl System for FakeBallManager {
    fn provides(provides: &mut Provides<Self>) {
      provides.add::<dyn BallManager>(|s| s);
    }
  }

  impl BallManager for FakeBallManager {
    fn eject(&mut self, launch: Launch, ctx: &ServiceContext) -> u64 {
      self.eject_many(1, launch, ctx)
    }
    fn eject_many(&mut self, count: u8, launch: Launch, _ctx: &ServiceContext) -> u64 {
      let mut ejects = self.ejects.lock().unwrap();
      ejects.push((count, launch));
      ejects.len() as u64
    }
    fn can_auto_launch(&self) -> bool {
      true
    }
    fn cancel_ejects(&mut self, _ctx: &ServiceContext) {}
    fn ejects_pending(&self) -> bool {
      false
    }
    fn balls_in_play(&self, _ctx: &ServiceContext) -> u8 {
      0
    }
    fn is_ball_in_plunge_lane(&self, _ctx: &ServiceContext) -> bool {
      false
    }
    fn establish_ball_count(&mut self, _ctx: &ServiceContext) {}
    fn remove_missing_ball(&mut self, _ctx: &ServiceContext) {}
    fn balls_missing(&self, _ctx: &ServiceContext) -> u8 {
      0
    }
    fn set_balls_held(&mut self, _holder: u64, _count: u8, _ctx: &ServiceContext) {}
    fn balls_held(&self) -> u8 {
      0
    }
    fn set_balls_locked(&mut self, _locker: u64, _count: u8, _ctx: &ServiceContext) {}
    fn balls_locked(&self) -> u8 {
      0
    }
  }

  struct Fixture {
    save: BallSaveSystem,
    ctx: TestContext,
    ejects: Arc<Mutex<Vec<(u8, Launch)>>>,
  }

  impl Fixture {
    fn spawn() -> Self {
      Self::with(BallSaveSystem::new().grace_period(Duration::from_secs(2)))
    }

    fn with(mut save: BallSaveSystem) -> Self {
      let mut ctx = TestContext::default();
      let balls = FakeBallManager::default();
      let ejects = balls.ejects.clone();
      ctx.insert_system(balls);
      save.on_spawn(&ctx.sys_ctx());
      Self { save, ctx, ejects }
    }

    fn request(&mut self, id: u64, secs: u64) {
      self
        .save
        .request(id, Duration::from_secs(secs), &self.ctx.svc_ctx());
    }

    fn request_until_released(&mut self, id: u64) {
      self.save.request_until_released(id, &self.ctx.svc_ctx());
    }

    fn release(&mut self, id: u64) {
      self.save.release(id, &self.ctx.svc_ctx());
    }

    fn tick(&mut self, secs: u64) {
      self
        .save
        .on_tick(Duration::from_secs(secs), &self.ctx.sys_ctx());
    }

    /// Hand ball save the `BallDraining` step for a drain of `count` balls
    fn drain(&mut self, count: u8) {
      let draining = BallDraining {
        player: 0,
        team: 0,
        turn: 0,
        count,
        in_play: 0,
      };
      self.save.on_routine(&draining, &self.ctx.sys_ctx());
    }

    fn saved_events(&mut self) -> Vec<u8> {
      self
        .ctx
        .events_emitted()
        .iter()
        .filter_map(|e| e.event.downcast_ref::<BallSaved>())
        .map(|e| e.count)
        .collect()
    }

    fn ejects(&self) -> Vec<(u8, Launch)> {
      self.ejects.lock().unwrap().clone()
    }
  }

  #[test]
  fn without_requests_drains_stand() {
    let mut f = Fixture::spawn();
    assert!(!f.save.is_saving());
    f.drain(1);
    assert!(f.ctx.routine_step_completed::<BallDraining>());
    assert!(f.ejects().is_empty());
  }

  #[test]
  fn while_requested_drains_are_relaunched_and_halt_the_routine() {
    let mut f = Fixture::spawn();
    f.request(A, 10);
    f.drain(2);
    assert!(f.ctx.routine_halted::<BallDraining>());
    assert_eq!(f.ejects(), vec![(2, Launch::Auto)]);
  }

  #[test]
  fn saved_drains_emit_ball_saved() {
    let mut f = Fixture::spawn();
    f.request(A, 10);
    f.drain(2);
    assert_eq!(f.saved_events(), vec![2]);
  }

  #[test]
  fn saved_balls_are_counted() {
    let mut f = Fixture::spawn();
    f.drain(1); // not saving
    f.request(A, 10);
    f.drain(2);
    let counts: Vec<_> = f
      .ctx
      .base
      .metrics
      .take_batch()
      .counts
      .iter()
      .map(|delta| (delta.metric, delta.count))
      .collect();
    assert_eq!(counts, vec![("ball_saves", 2)]);
  }

  #[test]
  fn timed_request_expires_then_grace_period_keeps_saving() {
    let mut f = Fixture::spawn();
    f.request(A, 5);
    f.tick(5);
    assert!(f.save.requests.is_empty());
    assert!(f.save.is_saving(), "grace period");

    f.tick(2);
    assert!(!f.save.is_saving());
  }

  #[test]
  fn overlapping_requests_run_to_the_later_deadline() {
    let mut f = Fixture::spawn();
    f.request(A, 5);
    f.request(B, 12);
    f.tick(6);
    assert!(f.save.is_saving());
    assert!(!f.save.requests.contains_key(&A));
    assert!(f.save.requests.contains_key(&B));
    assert!(f.save.grace_remaining.is_zero(), "no grace while B remains");
  }

  #[test]
  fn new_request_replaces_the_same_systems_previous_one() {
    let mut f = Fixture::spawn();
    f.request(A, 12);
    f.request(A, 2);
    f.tick(2);
    assert!(f.save.requests.is_empty(), "the 12s request was replaced");
  }

  #[test]
  fn request_until_released_lasts_until_released_then_grace() {
    let mut f = Fixture::spawn();
    f.request_until_released(A);
    f.tick(60);
    assert!(f.save.requests.contains_key(&A));

    f.release(A);
    assert!(f.save.is_saving(), "grace period");
    f.tick(2);
    assert!(!f.save.is_saving());
  }

  #[test]
  fn releasing_only_removes_that_systems_request() {
    let mut f = Fixture::spawn();
    f.request_until_released(A);
    f.release(B);
    assert!(f.save.requests.contains_key(&A));
  }

  #[test]
  fn despawned_systems_request_is_cleared() {
    let mut f = Fixture::spawn();
    f.request_until_released(A);
    f.request_until_released(B);
    f.save.on_event(&SystemDespawned::new(A), &f.ctx.sys_ctx());
    assert!(!f.save.requests.contains_key(&A));
    assert!(f.save.requests.contains_key(&B));
  }

  #[test]
  fn turn_start_requests_a_save() {
    let mut f = Fixture::spawn();
    f.save.on_event(
      &TurnActive {
        player: 0,
        team: 0,
        turn: 0,
      },
      &f.ctx.sys_ctx(),
    );
    assert!(f.save.is_saving());
    f.tick(8);
    assert!(f.save.requests.is_empty());
  }

  #[test]
  fn zero_ball_save_time_turn_start_requests_nothing() {
    let mut f = Fixture::spawn();
    f.ctx
      .svc_ctx()
      .config
      .set(&configs::BALL_SAVE_TIME, Duration::ZERO);
    f.save.on_event(
      &TurnActive {
        player: 0,
        team: 0,
        turn: 0,
      },
      &f.ctx.sys_ctx(),
    );
    assert!(!f.save.is_saving());
  }

  #[test]
  fn a_turn_starting_clears_everything_without_grace() {
    let mut f = Fixture::spawn();
    f.request(A, 10);
    f.request_until_released(B);
    f.save.on_event(
      &RoutineStarted {
        routine: TurnStarting {
          player: 0,
          team: 0,
          turn: 1,
          reason: crate::TurnStartReason::Ordered,
        },
      },
      &f.ctx.sys_ctx(),
    );
    assert!(!f.save.is_saving());
    f.drain(1);
    assert!(f.ctx.routine_step_completed::<BallDraining>());
  }
}
