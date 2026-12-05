//! # Slots
//!
//! A slot is something only one system can occupy at a time, such as what the machine is running (a game, a jukebox, a
//! coil test), or which game mode is running. Systems claim it for themselves, and a system that should only run while it
//! holds the slot says so in `is_active`. Frontbox has one, [`MachineProgram`], and a game adds its own:
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! /// Which mode is running
//! #[derive(Slot)]
//! pub struct Mode;
//!
//! struct Hurryup;
//!
//! impl System for Hurryup {
//!   fn is_active(&self, ctx: &SystemContext) -> bool {
//!     ctx.slots.holds::<Mode>()
//!   }
//! }
//! ```
//!
//! Each slot is its own type, so a system can hold several, and holding one says nothing about another.
//!
//! ## Claiming
//!
//! - [`claim`](ContextSlots::claim) takes the slot if no one holds it, and is refused if someone does.
//! - [`take_over`](ContextSlots::take_over) takes the slot whoever holds it. The holder becomes a previous holder.
//! - [`release`](ContextSlots::release) gives it up. The most recent previous holder gets it back, if there is one,
//!   so a system that took over from another hands back to it when it's done. See
//!   [taking over and handing back](#taking-over-and-handing-back).
//!
//! Only a system can claim or release a slot for itself. Another system that wants it to run (a menu starting a coil
//! test) calls one of its public methods, which claims the slot with the system's own context:
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! pub struct CoilTest {
//!   handle: SystemHandle,
//! }
//!
//! impl CoilTest {
//!   /// Starts the coil test, taking over from whatever the machine is doing until it's done
//!   pub fn start(&mut self, ctx: &ServiceContext) {
//!     ctx.for_system(self.handle).slots.take_over::<MachineProgram>();
//!   }
//! }
//! ```
//!
//! A slot changes at once, unlike a state: the system that claims it holds it on the next line. [`SlotChanged<S>`] is
//! broadcast after, in queue order, as an event is.
//!
//! The slot never makes a system active or inactive itself. A system is inactive while it doesn't hold the slot
//! because its `is_active` says so, and its children are inactive with it, as under any inactive parent. Its timers
//! don't count down while it's inactive, so a system that loses the slot to another and gets it back picks up where
//! it was.
//!
//! ## Taking over and handing back
//!
//! A slot keeps a list of the systems it was taken over from, most recent last. A release gives the slot to the last
//! one on the list, so take overs are undone in reverse order:
//!
//! | Call                  | Holder | Previous holders |
//! | --------------------- | ------ | ---------------- |
//! | game `claim`          | game   |                  |
//! | menu `take_over`      | menu   | game             |
//! | coil test `take_over` | test   | game, menu       |
//! | coil test `release`   | menu   | game             |
//! | menu `release`        | game   |                  |
//! | game `release`        | no one |                  |
//!
//! A previous holder doesn't hold the slot: `holds` is false for it, and a `claim` from it is refused like anyone
//! else's. If its `is_active` follows the slot, it gets `on_deactivate` when it's taken over from and `on_reactivate`
//! when the slot comes back. It isn't asked: a system that shouldn't pick up where it was (a game that should end
//! rather than go on) decides that in `on_reactivate`, or gives up its place while it waits.
//!
//! [`SlotChanged<S>`] goes to every active system, as any event does, and the slot has already changed by then. So a
//! system whose `is_active` follows the slot doesn't hear the change that takes the slot from it (it's inactive), and
//! does hear the one that gives it back ([`SlotChangedReason::ReturnedToPrevious`]), after its `on_reactivate`.
//!
//! - A previous holder that calls `release` comes off the list, and no longer gets the slot back. The holder keeps it,
//!   so no [`SlotChanged<S>`] is broadcast.
//! - A previous holder that calls `take_over` becomes the holder and comes off the list. The system it took over from
//!   goes on the list in its place.
//! - `claim` and `take_over` from the holder itself change nothing.
//!
//! ## Despawning
//!
//! When the holder is despawned, the most recent previous holder gets the slot back
//! ([`SlotChangedReason::HolderDespawned`]). A previous holder that's despawned is forgotten.

use std::any::{Any, TypeId, type_name};
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;

use crate::app::event_box::EventBox;
use crate::prelude::app_tracer::TraceEvent;
use crate::prelude::*;

/// Something only one system can hold at a time. See [slots](crate::systems::slot).
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// /// Which mode is running
/// #[derive(Slot)]
/// pub struct Mode;
/// ```
pub trait Slot: 'static {}

/// The program the machine is running, one at a time: a game, a jukebox, the operator menu, a coil
/// test. Nothing holding it is attract mode.
///
/// A system that does one of these holds it while it runs, and is active only then:
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// struct Jukebox {
///   handle: SystemHandle,
/// }
///
/// impl Jukebox {
///   /// Starts playing, if the machine isn't doing anything else. Returns whether it started.
///   pub fn start(&mut self, ctx: &ServiceContext) -> bool {
///     ctx.for_system(self.handle).slots.claim::<MachineProgram>().is_ok()
///   }
/// }
///
/// impl System for Jukebox {
///   fn on_spawn(&mut self, ctx: &SystemContext) {
///     self.handle = ctx.handle();
///   }
///
///   fn is_active(&self, ctx: &SystemContext) -> bool {
///     ctx.slots.holds::<MachineProgram>()
///   }
/// }
/// ```
#[derive(Slot)]
pub struct MachineProgram;

/// The system holding a slot
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SlotHolder {
  /// The system's id
  pub id: u64,
  /// The system's name, for showing who holds it
  pub name: &'static str,
}

/// A [`claim`](ContextSlots::claim) was refused, as another system holds the slot
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotHeld {
  pub holder: SlotHolder,
}

/// Why a slot changed hands, in [`SlotChanged<S>`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum SlotChangedReason {
  /// Claimed while no one held it
  Claimed,
  /// Taken over from the system that held it, which became a previous holder
  TakenOver,
  /// Released, with no previous holder to give it back to
  Released,
  /// Released, and given back to the most recent previous holder
  ReturnedToPrevious,
  /// The holder was despawned. The most recent previous holder has it, if there was one.
  HolderDespawned,
}

/// Broadcast when the slot `S` changes hands. See [slots](crate::systems::slot).
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # struct Attract;
/// impl System for Attract {
///   fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
///     if let Some(changed) = event.downcast_ref::<SlotChanged<MachineProgram>>()
///       && changed.to.is_none()
///     {
///       // the machine has nothing to do
///     }
///   }
/// }
/// ```
pub struct SlotChanged<S: Slot> {
  pub from: Option<SlotHolder>,
  pub to: Option<SlotHolder>,
  pub reason: SlotChangedReason,
  slot: PhantomData<fn() -> S>,
}

impl<S: Slot> SlotChanged<S> {
  fn new(from: Option<SlotHolder>, to: Option<SlotHolder>, reason: SlotChangedReason) -> Self {
    Self {
      from,
      to,
      reason,
      slot: PhantomData,
    }
  }
}

// by hand: the JSON names the slot type
impl<S: Slot> Event for SlotChanged<S> {
  fn as_any(&self) -> &dyn Any {
    self
  }

  fn to_json(&self) -> Option<serde_json::Value> {
    Some(serde_json::json!({
      "name": type_name::<S>(),
      "from": self.from,
      "to": self.to,
      "reason": self.reason,
    }))
  }
}

/// Every slot that's been claimed, held for the whole app, so a claim takes effect at once
#[derive(Default)]
pub(crate) struct Slots {
  entries: RefCell<HashMap<TypeId, SlotEntry>>,
}

impl Slots {
  pub(crate) fn holder<S: Slot>(&self) -> Option<SlotHolder> {
    self
      .entries
      .borrow()
      .get(&TypeId::of::<S>())
      .and_then(|entry| entry.holder)
  }

  /// `system` takes `S` if no one holds it. Returns the event to broadcast, or who holds it.
  pub(crate) fn claim<S: Slot>(&self, system: SlotHolder) -> Result<Option<SlotUpdate>, SlotHeld> {
    let mut entries = self.entries.borrow_mut();
    let entry = entries
      .entry(TypeId::of::<S>())
      .or_insert_with(SlotEntry::new::<S>);
    match entry.holder {
      Some(holder) if holder.id == system.id => Ok(None),
      Some(holder) => Err(SlotHeld { holder }),
      None => Ok(Some(
        entry.change_to(Some(system), SlotChangedReason::Claimed),
      )),
    }
  }

  /// `system` takes `S`, and whoever held it becomes a previous holder. Returns the event to broadcast.
  pub(crate) fn take_over<S: Slot>(&self, system: SlotHolder) -> Option<SlotUpdate> {
    let mut entries = self.entries.borrow_mut();
    let entry = entries
      .entry(TypeId::of::<S>())
      .or_insert_with(SlotEntry::new::<S>);
    match entry.holder {
      Some(holder) if holder.id == system.id => None,
      Some(holder) => {
        // one waiting to get it back takes it now, so it isn't waiting behind itself
        entry.previous.retain(|previous| previous.id != system.id);
        entry.previous.push(holder);
        Some(entry.change_to(Some(system), SlotChangedReason::TakenOver))
      }
      // with no holder, no one is waiting to get it back
      None => Some(entry.change_to(Some(system), SlotChangedReason::Claimed)),
    }
  }

  /// The system with id `system` gives up `S`. Returns the event to broadcast, or `Err` if it neither held it nor was
  /// waiting to get it back.
  pub(crate) fn release<S: Slot>(&self, system: u64) -> Result<Option<SlotUpdate>, ()> {
    let mut entries = self.entries.borrow_mut();
    let Some(entry) = entries.get_mut(&TypeId::of::<S>()) else {
      return Err(());
    };
    if entry.holder.is_some_and(|holder| holder.id == system) {
      let next = entry.previous.pop();
      let change = match next {
        Some(_) => SlotChangedReason::ReturnedToPrevious,
        None => SlotChangedReason::Released,
      };
      return Ok(Some(entry.change_to(next, change)));
    }
    // a previous holder giving up getting it back
    match entry.forget_previous(system) {
      true => Ok(Some(entry.update(None))),
      false => Err(()),
    }
  }

  /// The system with id `system` was despawned: it lets go of every slot it held or was waiting to get back. Returns
  /// the updates to broadcast.
  pub(crate) fn forget(&self, system: u64) -> Vec<SlotUpdate> {
    let mut entries = self.entries.borrow_mut();
    let mut updates = Vec::new();
    for entry in entries.values_mut() {
      let was_waiting = entry.forget_previous(system);
      if entry.holder.is_some_and(|holder| holder.id == system) {
        let next = entry.previous.pop();
        updates.push(entry.change_to(next, SlotChangedReason::HolderDespawned));
      } else if was_waiting {
        updates.push(entry.update(None));
      }
    }
    updates
  }
}

/// A slot changed: the `SlotChanged` to broadcast if it changed hands, and what to tell tracers
pub(crate) struct SlotUpdate {
  /// `None` when only the systems waiting to get it back changed
  pub(crate) changed: Option<EventBox>,
  pub(crate) trace: TraceEvent,
}

/// One slot: who holds it, and who held it before and gets it back
struct SlotEntry {
  /// The slot type's name
  name: &'static str,
  holder: Option<SlotHolder>,
  /// Most recent last
  previous: Vec<SlotHolder>,
  /// Makes the slot's `SlotChanged`, which needs its type
  changed: fn(Option<SlotHolder>, Option<SlotHolder>, SlotChangedReason) -> EventBox,
}

impl SlotEntry {
  fn new<S: Slot>() -> Self {
    Self {
      name: type_name::<S>(),
      holder: None,
      previous: Vec::new(),
      changed: |from, to, change| EventBox::new(SlotChanged::<S>::new(from, to, change)),
    }
  }

  /// Gives the slot to `to`
  fn change_to(&mut self, to: Option<SlotHolder>, reason: SlotChangedReason) -> SlotUpdate {
    let from = std::mem::replace(&mut self.holder, to);
    self.update(Some((self.changed)(from, to, reason)))
  }

  /// Takes `system` off the systems waiting to get the slot back. Returns whether it was one.
  fn forget_previous(&mut self, system: u64) -> bool {
    let waiting = self.previous.len();
    self.previous.retain(|previous| previous.id != system);
    self.previous.len() < waiting
  }

  /// The slot as it is now, for tracers, with `changed` to broadcast
  fn update(&self, changed: Option<EventBox>) -> SlotUpdate {
    SlotUpdate {
      changed,
      trace: TraceEvent::SlotChange {
        name: self.name,
        holder: self.holder,
        previous: self.previous.clone(),
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::{Arc, Mutex};

  use super::*;
  use crate::app::run_loop::harness::Harness;
  use crate::prelude::app_message::AppMessage;

  #[derive(Slot)]
  struct Mode;

  #[derive(Slot)]
  struct Multiball;

  struct Plain;
  impl System for Plain {}

  /// Another, as only one system of a type is spawned at the top level
  struct Numbered<const N: usize>;
  impl<const N: usize> System for Numbered<N> {}

  /// Two systems, and a context to act as each
  fn two() -> (TestContext, SystemHandle, SystemHandle) {
    let mut context = TestContext::default();
    let a = context.insert_system(Plain);
    let b = context.insert_system(Plain);
    (context, a, b)
  }

  fn slots<'a>(context: &'a TestContext, system: SystemHandle) -> ContextSlots<'a> {
    context.svc_ctx().for_system(system).slots
  }

  /// The changes to `Mode` broadcast since the last call
  fn changes(context: &mut TestContext) -> Vec<(Option<u64>, Option<u64>, SlotChangedReason)> {
    context
      .events_emitted()
      .iter()
      .filter_map(|event| event.event.downcast_ref::<SlotChanged<Mode>>())
      .map(|changed| {
        (
          changed.from.map(|holder| holder.id),
          changed.to.map(|holder| holder.id),
          changed.reason,
        )
      })
      .collect()
  }

  #[test]
  fn a_claim_takes_an_empty_slot_and_is_refused_while_another_holds_it() {
    let (mut context, a, b) = two();
    assert_eq!(slots(&context, a).holder::<Mode>(), None);

    assert!(slots(&context, a).claim::<Mode>().is_ok());
    assert!(slots(&context, a).holds::<Mode>());
    let refused = slots(&context, b).claim::<Mode>().unwrap_err();
    assert_eq!(refused.holder.id, a.id);
    assert!(!slots(&context, b).holds::<Mode>());
    assert_eq!(
      changes(&mut context),
      [(None, Some(a.id), SlotChangedReason::Claimed)]
    );
  }

  #[test]
  fn claiming_a_slot_already_held_changes_nothing() {
    let (mut context, a, _) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    changes(&mut context);
    assert!(slots(&context, a).claim::<Mode>().is_ok());
    slots(&context, a).take_over::<Mode>();
    assert_eq!(changes(&mut context), []);
  }

  #[test]
  fn releasing_gives_the_slot_back_to_the_system_taken_over_from() {
    let (mut context, a, b) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    slots(&context, b).take_over::<Mode>();
    assert!(slots(&context, b).holds::<Mode>());
    assert!(!slots(&context, a).holds::<Mode>());

    slots(&context, b).release::<Mode>();
    assert!(slots(&context, a).holds::<Mode>());
    slots(&context, a).release::<Mode>();
    assert_eq!(slots(&context, a).holder::<Mode>(), None);
    assert_eq!(
      changes(&mut context),
      [
        (None, Some(a.id), SlotChangedReason::Claimed),
        (Some(a.id), Some(b.id), SlotChangedReason::TakenOver),
        (
          Some(b.id),
          Some(a.id),
          SlotChangedReason::ReturnedToPrevious
        ),
        (Some(a.id), None, SlotChangedReason::Released),
      ]
    );
  }

  #[test]
  fn taking_over_an_empty_slot_claims_it() {
    let (mut context, a, _) = two();
    slots(&context, a).take_over::<Mode>();
    assert!(slots(&context, a).holds::<Mode>());
    assert_eq!(
      changes(&mut context),
      [(None, Some(a.id), SlotChangedReason::Claimed)]
    );
  }

  #[test]
  fn a_previous_holder_that_releases_no_longer_gets_the_slot_back() {
    let (mut context, a, b) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    slots(&context, b).take_over::<Mode>();
    changes(&mut context);

    slots(&context, a).release::<Mode>();
    assert!(slots(&context, b).holds::<Mode>(), "the holder keeps it");
    assert_eq!(changes(&mut context), [], "who holds it didn't change");
    slots(&context, b).release::<Mode>();
    assert_eq!(slots(&context, b).holder::<Mode>(), None);
  }

  #[test]
  fn tracers_hear_every_change_to_who_gets_the_slot_back() {
    let (mut context, a, b) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    slots(&context, b).take_over::<Mode>();
    slots(&context, a).release::<Mode>();
    let traced: Vec<_> = context
      .traces()
      .into_iter()
      .filter_map(|trace| match trace {
        TraceEvent::SlotChange {
          holder, previous, ..
        } => Some((
          holder.map(|holder| holder.id),
          previous.iter().map(|holder| holder.id).collect::<Vec<_>>(),
        )),
        _ => None,
      })
      .collect();
    assert_eq!(
      traced,
      [
        (Some(a.id), vec![]),
        (Some(b.id), vec![a.id]),
        (Some(b.id), vec![]),
      ],
      "the last, a previous holder giving up, changes no hands"
    );
  }

  #[test]
  fn taking_the_slot_back_from_the_system_that_took_it_over_doesnt_wait_behind_itself() {
    let (context, a, b) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    slots(&context, b).take_over::<Mode>();
    slots(&context, a).take_over::<Mode>();
    slots(&context, a).release::<Mode>();
    assert!(slots(&context, b).holds::<Mode>());
    slots(&context, b).release::<Mode>();
    assert_eq!(slots(&context, b).holder::<Mode>(), None);
  }

  #[test]
  fn releasing_a_slot_not_held_does_nothing() {
    let (mut context, a, b) = two();
    slots(&context, a).release::<Mode>();
    slots(&context, a).claim::<Mode>().unwrap();
    changes(&mut context);
    slots(&context, b).release::<Mode>();
    assert!(slots(&context, a).holds::<Mode>());
    assert_eq!(changes(&mut context), []);
  }

  #[test]
  fn each_slot_type_is_held_on_its_own() {
    let (context, a, b) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    assert!(slots(&context, b).claim::<Multiball>().is_ok());
    assert!(slots(&context, a).claim::<Multiball>().is_err());
    assert!(slots(&context, a).holds::<Mode>());
    assert!(!slots(&context, a).holds::<Multiball>());
  }

  #[test]
  fn the_holder_is_named_for_showing() {
    let (context, a, _) = two();
    slots(&context, a).claim::<Mode>().unwrap();
    assert!(
      slots(&context, a)
        .holder::<Mode>()
        .unwrap()
        .name
        .ends_with("Plain")
    );
  }

  /// Runs while it holds `Mode`, logging when it starts and stops
  struct Follower(Arc<Mutex<Vec<&'static str>>>);

  impl System for Follower {
    fn is_active(&self, ctx: &SystemContext) -> bool {
      ctx.slots.holds::<Mode>()
    }

    fn on_deactivate(&mut self, _ctx: &SystemContext) {
      self.0.lock().unwrap().push("deactivated");
    }

    fn on_reactivate(&mut self, _ctx: &SystemContext) {
      self.0.lock().unwrap().push("reactivated");
    }

    fn on_event(&mut self, event: &dyn Event, _ctx: &SystemContext) {
      if let Some(changed) = event.downcast_ref::<SlotChanged<Mode>>() {
        self.0.lock().unwrap().push(match changed.reason {
          SlotChangedReason::TakenOver => "heard taken over",
          SlotChangedReason::ReturnedToPrevious => "heard returned",
          _ => "heard another change",
        });
      }
    }
  }

  #[test]
  fn a_system_that_follows_the_slot_stops_while_another_holds_it_and_picks_up_again() {
    let mut h = Harness::new();
    let log = Arc::new(Mutex::new(Vec::new()));
    let follower = h.spawn(Follower(log.clone()));
    let other = h.spawn(Plain);
    h.service_context()
      .for_system(follower)
      .slots
      .claim::<Mode>()
      .unwrap();
    h.settle();
    log.lock().unwrap().clear();

    h.service_context()
      .for_system(other)
      .slots
      .take_over::<Mode>();
    h.settle();
    assert_eq!(*log.lock().unwrap(), ["deactivated"]);

    h.service_context()
      .for_system(other)
      .slots
      .release::<Mode>();
    h.settle();
    assert_eq!(
      *log.lock().unwrap(),
      ["deactivated", "reactivated", "heard returned"],
      "inactive by the time the take over is broadcast, and active again for the return"
    );
  }

  #[test]
  fn a_despawned_holder_hands_the_slot_back_and_a_despawned_previous_holder_is_forgotten() {
    let mut h = Harness::new();
    let first = h.spawn(Plain);
    let second = h.spawn(Numbered::<2>);
    let third = h.spawn(Numbered::<3>);
    fn slots(h: &Harness, system: SystemHandle) -> ContextSlots<'_> {
      h.service_context().for_system(system).slots
    }
    slots(&h, first).claim::<Mode>().unwrap();
    slots(&h, second).take_over::<Mode>();
    slots(&h, third).take_over::<Mode>();

    h.send(AppMessage::DespawnSystem(second));
    h.settle();
    assert!(slots(&h, third).holds::<Mode>());

    h.send(AppMessage::DespawnSystem(third));
    h.settle();
    assert!(
      slots(&h, first).holds::<Mode>(),
      "the despawned previous holder was skipped"
    );

    h.send(AppMessage::DespawnSystem(first));
    h.settle();
    assert_eq!(
      h.service_context().for_system(first).slots.holder::<Mode>(),
      None
    );
  }
}
