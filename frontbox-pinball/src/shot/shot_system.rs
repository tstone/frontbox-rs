use std::any::type_name;
use std::marker::PhantomData;

use frontbox_core::prelude::*;
use frontbox_scene::{Completes, PlayableScene, SceneSystemExt};

use crate::TurnPhase;
use crate::shot::ShotHit;

/// A shot (orbit, ramp, lane, target): a switch the ball closes when the player makes the shot.
///
/// ## Usage
/// A machine has a ShotSystem per shot on the playfield, with `S` as a marker type for uniqueness.
///
/// ```rust,ignore
/// pub struct LeftOrbit;
/// pub struct ArcRamp;
///
/// app.system(
///   ShotSystem::<LeftOrbit>::new(left_orbit::SWITCH.name)
///     .dedupe_time(Duration::from_millis(250))
///     .back_entrance_switch(center_orbit::SWITCH.name, Duration::from_millis(800)),
/// );
/// app.system(
///   ShotSystem::<ArcRamp>::new(arc_ramp::OPTO.name)
///     .dedupe_time(Duration::from_millis(1500))
///     .hit_scene(arc_hit_scene),
/// );
///
/// // in on_event
/// if event.is::<ShotHit<LeftOrbit>>() { /* ... */ }
/// ```
///
/// ## Events
/// - [`ShotHit<S>`] each time the ball makes the shot
///
/// ## What counts as a hit
/// The switch closing counts as a hit, unless:
/// - No turn is being played (`TurnPhase::Starting` or `Active`), e.g. in attract mode or after a tilt.
/// - It's within [`dedupe_time`](Self::dedupe_time) of the last hit.
/// - A [`back_entrance_switch`](Self::back_entrance_switch) closed just before, so the ball is coming through the shot
///   from behind.
///
/// Ignored closures are logged at debug on `frontbox::shot`, to help tune the timings.
pub struct ShotSystem<S> {
  /// For logs
  name: &'static str,
  switch: &'static str,
  dedupe_time: Option<Duration>,
  back_entrances: Vec<BackEntrance>,
  hit_scene: Option<PlayableScene<Completes>>,
  /// Running for `dedupe_time` after a hit
  dedupe_timer: Option<u64>,
  shot: PhantomData<fn() -> S>,
}

impl<S: 'static> ShotSystem<S> {
  /// `switch` closes when the ball makes the shot
  pub fn new(switch: &'static str) -> Self {
    let name = type_name::<S>();
    Self {
      name: name.rsplit("::").next().unwrap_or(name),
      switch,
      dedupe_time: None,
      back_entrances: Vec::new(),
      hit_scene: None,
      dedupe_timer: None,
      shot: PhantomData,
    }
  }

  /// After a hit, the switch closing again within `time` isn't another hit. This is for a ball that crosses the switch
  /// twice for one shot, such as one that stalls on a ramp and rolls back down over it. Without it, every closure is a
  /// hit.
  ///
  /// `time` runs from the hit, and closures it ignores don't extend it.
  pub fn dedupe_time(mut self, time: Duration) -> Self {
    self.dedupe_time = Some(time);
    self
  }

  /// A switch the ball passes when it comes into this shot from behind, for shots that can be entered from either end
  /// (e.g. two orbits that feed each other). After `switch` closes, the next closure of this shot's switch within
  /// `window` is that ball coming through, and isn't a hit. Only that one closure is ignored, so a ball shot up this
  /// shot just after still counts.
  ///
  /// Can be called more than once, for a shot with several entrances from behind.
  pub fn back_entrance_switch(mut self, switch: &'static str, window: Duration) -> Self {
    self.back_entrances.push(BackEntrance {
      switch,
      window,
      timer: None,
    });
    self
  }

  /// A scene to play on each hit. It plays to its end, whatever the shot does next.
  pub fn hit_scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.hit_scene = Some(scene);
    self
  }

  fn on_switch_closed(&mut self, ctx: &SystemContext) {
    if !ctx
      .states
      .is_any(&[TurnPhase::Starting, TurnPhase::Active])
    {
      log::debug!(target: "frontbox::shot", "{} switch closed outside a turn. Not a hit.", self.name);
      return;
    }
    if self.dedupe_timer.is_some() {
      log::debug!(target: "frontbox::shot", "{} switch closed within its dedupe time. Not a hit.", self.name);
      return;
    }
    if let Some(entrance) = self
      .back_entrances
      .iter_mut()
      .find(|entrance| entrance.timer.is_some())
    {
      ctx.timers.cancel(entrance.timer.take());
      log::debug!(
        target: "frontbox::shot",
        "{} switch closed after {} closed. A ball coming through from behind, not a hit.",
        self.name,
        entrance.switch
      );
      return;
    }

    log::info!(target: "frontbox::shot", "{} hit", self.name);
    ctx.emit(ShotHit::<S>::new());
    if let Some(scene) = &self.hit_scene {
      ctx.play_scene(scene);
    }
    if let Some(time) = self.dedupe_time {
      self.dedupe_timer = Some(
        ctx
          .timers
          .start(ShotSignal::<S>::new(Step::DedupeExpired), time.once()),
      );
    }
  }

  fn on_back_entrance_closed(&mut self, index: usize, ctx: &SystemContext) {
    let entrance = &mut self.back_entrances[index];
    ctx.timers.cancel(entrance.timer.take());
    entrance.timer = Some(ctx.timers.start(
      ShotSignal::<S>::new(Step::BackEntranceExpired(index)),
      entrance.window.once(),
    ));
  }

  fn on_signal(&mut self, step: Step) {
    match step {
      Step::DedupeExpired => self.dedupe_timer = None,
      Step::BackEntranceExpired(index) => self.back_entrances[index].timer = None,
    }
  }
}

impl<S: 'static> System for ShotSystem<S> {
  fn description() -> Option<&'static str> {
    Some("A shot on the playfield: reports each time the ball makes it")
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(event) = event.downcast_ref::<SwitchClosed>() {
      if event.switch.name == self.switch {
        self.on_switch_closed(ctx);
      } else if let Some(index) = self
        .back_entrances
        .iter()
        .position(|entrance| entrance.switch == event.switch.name)
      {
        self.on_back_entrance_closed(index, ctx);
      }
    } else if let Some(signal) = event.downcast_ref::<ShotSignal<S>>() {
      self.on_signal(signal.step);
    }
  }
}

/// See [`ShotSystem::back_entrance_switch`]
struct BackEntrance {
  switch: &'static str,
  window: Duration,
  /// Running while a ball that passed `switch` may still come through
  timer: Option<u64>,
}

// -- Signals --

/// What the shot sends itself. Generic like the public events, so one shot doesn't act on another's.
#[derive(serde::Serialize, Event)]
struct ShotSignal<S> {
  step: Step,
  #[serde(skip)]
  shot: PhantomData<fn() -> S>,
}

impl<S> ShotSignal<S> {
  fn new(step: Step) -> Self {
    Self {
      step,
      shot: PhantomData,
    }
  }
}

#[derive(serde::Serialize, Clone, Copy)]
enum Step {
  DedupeExpired,
  /// The back entrance at this index in `back_entrances`
  BackEntranceExpired(usize),
}
