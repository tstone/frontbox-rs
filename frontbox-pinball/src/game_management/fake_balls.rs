use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use frontbox_core::prelude::*;

use crate::ball_management::{BallManager, Launch};

/// Ball management for tests, which only reports the balls in play it's told. A clone shares what it reports, so a
/// test keeps one and gives the other to the `TestContext`.
#[derive(Clone, Default)]
pub(crate) struct FakeBalls {
  in_play: Arc<AtomicU8>,
  ejects_pending: Arc<AtomicBool>,
}

impl FakeBalls {
  pub(crate) fn set_in_play(&self, in_play: u8) {
    self.in_play.store(in_play, Ordering::SeqCst);
  }

  pub(crate) fn set_ejects_pending(&self, pending: bool) {
    self.ejects_pending.store(pending, Ordering::SeqCst);
  }
}

impl System for FakeBalls {
  fn provides(provides: &mut Provides<Self>) {
    provides.add::<dyn BallManager>(|s| s);
  }
}

impl BallManager for FakeBalls {
  fn eject(&mut self, _launch: Launch, _ctx: &ServiceContext) -> u64 {
    0
  }
  fn eject_many(&mut self, _count: u8, _launch: Launch, _ctx: &ServiceContext) -> u64 {
    0
  }
  fn can_auto_launch(&self) -> bool {
    true
  }
  fn cancel_ejects(&mut self, _ctx: &ServiceContext) {}
  fn ejects_pending(&self) -> bool {
    self.ejects_pending.load(Ordering::SeqCst)
  }
  fn balls_in_play(&self, _ctx: &ServiceContext) -> u8 {
    self.in_play.load(Ordering::SeqCst)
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
