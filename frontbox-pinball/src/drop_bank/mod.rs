mod drop_bank_system;

pub use drop_bank_system::*;

use std::marker::PhantomData;

use frontbox_core::prelude::*;

// -- Drop Bank Events --
// Each is generic over the bank's marker type, as `DropBankSystem` is, so `DropBankCleared<Left>` is only ever the
// left bank's.

/// A target in the bank went down
#[derive(serde::Serialize, Event)]
pub struct DropTargetHit<B> {
  /// Which target, by its place in the list the bank was made with, from 0
  pub target: usize,
  #[serde(skip)]
  bank: PhantomData<fn() -> B>,
}

impl<B> DropTargetHit<B> {
  pub fn new(target: usize) -> Self {
    Self {
      target,
      bank: PhantomData,
    }
  }
}

/// Every target in the bank is down. Emitted after the last target's `DropTargetHit`, and once until the bank is reset.
#[derive(serde::Serialize, Event)]
pub struct DropBankCleared<B> {
  #[serde(skip)]
  bank: PhantomData<fn() -> B>,
}

impl<B> DropBankCleared<B> {
  pub fn new() -> Self {
    Self { bank: PhantomData }
  }
}

/// Every target in the bank went down within the bank's sweep window, counted from the first of them. Emitted after
/// `DropBankCleared`.
#[derive(serde::Serialize, Event)]
pub struct DropBankSwept<B> {
  #[serde(skip)]
  bank: PhantomData<fn() -> B>,
}

impl<B> DropBankSwept<B> {
  pub fn new() -> Self {
    Self { bank: PhantomData }
  }
}
