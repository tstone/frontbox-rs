//! # Events
//!
//! Frontbox systems receive events through the `on_event` handler.
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! # struct Example;
//! impl System for Example {
//!   fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) { }
//! }
//! ```
//!
//! Events are typically handled by attempting a downcast into the expected type.
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! # struct Example;
//! impl System for Example {
//!   fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
//!     // detect if the event is of type `SwitchClosed`
//!     if let Some(e) = event.downcast_ref::<SwitchClosed>() {
//!       log::debug!("Switch {} was closed!", e.switch.name);
//!     }
//!
//!     // simple tests are also possible:
//!     let is_switch_closed = event.is::<SwitchClosed>();
//!   }
//! }
//! ```
//!
//! Events are both something that the framework provides (e.g. switch open/closed) and something that can be defined by the end user. Values must be thread safe (`Send + Sync`) and implement both `Event` and `serde::Serialize` (both derivable).
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! // Events can simply be a body-less struct representing a typed thing
//! #[derive(Serialize, Event)]
//! pub struct MyCustomThing;
//!
//! // Events can also contain data
//! #[derive(Serialize, Event)]
//! pub struct MyCustomThing2 {
//!   pub prop1: u8,
//!   pub prop2: String,
//! }
//!
//! #[derive(Serialize, Event)]
//! pub struct MyTupleLikeThing(i8, i8);
//! ```
//!
//! #### Emitting Event
//!
//! Events are broadcast to to all systems. While it's technically possible for every system to emit every event, in practice typically only a small handle of systems emit a particular event.
//!
//! ```rust
//! # use frontbox_core::prelude::*;
//! # #[derive(Serialize, Event)]
//! # pub struct MyCustomThing2 { pub prop1: u8, pub prop2: String }
//! # struct Example;
//! # fn example(ctx: &SystemContext) {
//! ctx.emit(MyCustomThing2 { prop1: 4, prop2: "example".to_string() });
//! # }
//!
//! // ...
//!
//! impl System for Example {
//!   fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
//!     if let Some(custom) = event.downcast_ref::<MyCustomThing2>() {
//!       log::debug!("Custom thing happened with {}, {}", custom.prop1, custom.prop2);
//!     }
//!   }
//! }
//! ```
//!
//! ##### Event Layering
//!
//! Sometimes systems receive lower level events (e.g. switch state changed) and process them into higher level events. These higher level events themselves get processed into game level events.
//!
//! For example...
//!
//! - The framework might emit a `SwitchClosed` event
//! - The `Trough` system interprets this and emits `TroughOccupancyChanged`
//! - Ball management interprets that and may emit `BallsExitedPlay`
//! - These ball level events are received by a game manager that may start the `TurnEnding` routine.

use crate::prelude::*;
use std::any::Any;

/// An event is something which has happened in the world, such as a switch changing state, a game mode starting, a player scoring points, etc.
///
/// - Events names are written in the past tense
/// - Events can be any thread-safe value (blanket `impl` on `Any`)
/// - Events must always implement `Event` and `serde::Serialize` (both derivable)
///
/// # Examples
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// #[derive(serde::Serialize, Event)]
/// pub struct ExampleEvent1;
///
/// #[derive(serde::Serialize, Event)]
/// pub struct ExampleEvent2(pub u64);
///
/// #[derive(serde::Serialize, Event)]
/// pub struct ExampleEvent3 {
///   pub id: u64
/// }
/// ```
pub trait Event: Any + Send + Sync {
  fn as_any(&self) -> &dyn Any;
  fn to_json(&self) -> Option<serde_json::Value>;

  /// The event's type name, as [`std::any::type_name`] gives it, for an event held as `dyn Event`
  fn type_name(&self) -> &'static str {
    std::any::type_name::<Self>()
  }
}

pub trait EventExt {
  /// Returns true if the event is of the given type `T`
  ///
  /// ```rust
  /// # use frontbox_core::prelude::*;
  /// # #[derive(Serialize, Event)]
  /// # struct ExampleEvent1;
  /// # #[derive(Serialize, Event)]
  /// # struct ExampleEvent2;
  /// let event: &dyn Event = &ExampleEvent1;
  ///
  /// assert!(event.is::<ExampleEvent1>());
  /// assert!(!event.is::<ExampleEvent2>());
  /// ```
  fn is<T: Any>(&self) -> bool;

  /// Returns a casted reference to `T`, if value is of type `T`. Otherwise returns `None`.
  ///
  /// ```rust
  /// # use frontbox_core::prelude::*;
  /// # #[derive(Serialize, Event)]
  /// # struct ExampleEvent;
  /// # let event: &dyn Event = &ExampleEvent;
  /// if let Some(event) = event.downcast_ref::<ExampleEvent>() {
  ///   // do something with event
  /// }
  /// ```
  fn downcast_ref<T: Any>(&self) -> Option<&T>;
}

impl EventExt for dyn Event {
  fn is<T: Any>(&self) -> bool {
    self.as_any().is::<T>()
  }

  fn downcast_ref<T: Any>(&self) -> Option<&T> {
    self.as_any().downcast_ref::<T>()
  }
}

/// Event that happens when a new system is spawned. This is fired automatically by the framework.
#[derive(serde::Serialize, Event, Debug, Clone, Copy)]
pub struct SystemSpawned {
  pub id: u64,
}

impl SystemSpawned {
  pub fn new(id: u64) -> Self {
    Self { id }
  }
}

/// Event that happens when an existing system is despawned, itself or along with its parent. This is fired
/// automatically by the framework.
#[derive(serde::Serialize, Event, Debug, Clone, Copy)]
pub struct SystemDespawned {
  pub id: u64,
}

impl SystemDespawned {
  pub fn new(id: u64) -> Self {
    Self { id }
  }
}

/// Event that happens when a system stops being active: its `is_active` turned false, its parent deactivated it, or an
/// ancestor stopped being active. Fired automatically by the framework, after the system's `on_deactivate`.
#[derive(serde::Serialize, Event, Debug, Clone, Copy)]
pub struct SystemDeactivated {
  pub id: u64,
}

impl SystemDeactivated {
  pub fn new(id: u64) -> Self {
    Self { id }
  }
}

/// Event that happens when an inactive system becomes active again. Fired automatically by the framework, after the
/// system's `on_reactivate`.
#[derive(serde::Serialize, Event, Debug, Clone, Copy)]
pub struct SystemReactivated {
  pub id: u64,
}

impl SystemReactivated {
  pub fn new(id: u64) -> Self {
    Self { id }
  }
}
