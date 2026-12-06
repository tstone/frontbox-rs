use std::any::TypeId;
use std::fmt::Debug;

use fast_protocol::SwitchState;

use crate::prelude::app_tracer::TraceEvent;
use crate::prelude::*;
use crate::systems::routine::RoutineStart;
use crate::systems::state::StoredState;

pub enum AppMessage {
  EmitEvent(Option<u64>, EventBox),
  // Broadcast an event emitted by the given system to it first, then queue `EmitEventToOthers` for everyone else, so
  // whatever it queues in response lands before they get it (run loop internal)
  EmitEventOriginFirst(SystemHandle, EventBox),
  // The rest of an `EmitEventOriginFirst`: broadcast to every system but the given one, which already handled it (run loop internal)
  EmitEventToOthers(SystemHandle, EventBox),
  Shutdown(ShutdownScope),
  SwitchStateChange(usize, SwitchState),
  SyncSwitchStates(Vec<SwitchState>),
  MachineDisconnected,
  /// The machine reconnected to the hardware, which reported these switch states
  MachineReconnected(Vec<SwitchState>),
  ConfigChanged(&'static str),
  DriverModeChange(usize, DriverMode),
  /// Spawn a child of the system
  SpawnSystem(SystemHandle, SpawnableSystemContainer),
  /// As `SpawnSystem`, for a child that's found wherever its parent is
  SpawnPublicSystem(SystemHandle, SpawnableSystemContainer),
  ReplaceSystem(SystemHandle, SpawnableSystemContainer),
  DespawnSystem(SystemHandle),
  /// The system lets its child with this id run again
  ActivateChild(SystemHandle, u64),
  /// The system stops its child with this id
  DeactivateChild(SystemHandle, u64),
  /// The system despawns its child with this id
  DespawnChild(SystemHandle, u64),
  CreateTimer(SystemHandle, u64, Timer, Vec<Box<dyn Event>>),
  CancelTimer(SystemHandle, u64),
  SetTimerPaused(SystemHandle, u64, bool),
  StartRoutine(RoutineStart),
  /// The origin cancels the routine with this id
  CancelRoutine(SystemHandle, u64),
  CompleteRoutineStep(SystemHandle, TypeId),
  HaltRoutine(SystemHandle, TypeId),
  /// Hand a started routine to its first participant, once its `RoutineStarted` has gone out
  BeginRoutine(TypeId),
  /// A system's own `is_active` changed, noticed while handling something else
  SystemActivityChanged(SystemHandle),
  SetState(StoredState),
  TracerEvent(TraceEvent),
}

impl AppMessage {
  /// The variant's name, for tracers
  pub(crate) fn label(&self) -> &'static str {
    match self {
      AppMessage::EmitEvent(..) => "EmitEvent",
      AppMessage::EmitEventOriginFirst(..) => "EmitEventOriginFirst",
      AppMessage::EmitEventToOthers(..) => "EmitEventToOthers",
      AppMessage::Shutdown(_) => "Shutdown",
      AppMessage::SwitchStateChange(..) => "SwitchStateChange",
      AppMessage::SyncSwitchStates(_) => "SyncSwitchStates",
      AppMessage::MachineDisconnected => "MachineDisconnected",
      AppMessage::MachineReconnected(_) => "MachineReconnected",
      AppMessage::ConfigChanged(_) => "ConfigChanged",
      AppMessage::DriverModeChange(..) => "DriverModeChange",
      AppMessage::SpawnSystem(..) => "SpawnSystem",
      AppMessage::SpawnPublicSystem(..) => "SpawnPublicSystem",
      AppMessage::ReplaceSystem(..) => "ReplaceSystem",
      AppMessage::DespawnSystem(_) => "DespawnSystem",
      AppMessage::ActivateChild(..) => "ActivateChild",
      AppMessage::DeactivateChild(..) => "DeactivateChild",
      AppMessage::DespawnChild(..) => "DespawnChild",
      AppMessage::CreateTimer(..) => "CreateTimer",
      AppMessage::CancelTimer(..) => "CancelTimer",
      AppMessage::SetTimerPaused(..) => "SetTimerPaused",
      AppMessage::StartRoutine(_) => "StartRoutine",
      AppMessage::CancelRoutine(..) => "CancelRoutine",
      AppMessage::CompleteRoutineStep(..) => "CompleteRoutineStep",
      AppMessage::HaltRoutine(..) => "HaltRoutine",
      AppMessage::BeginRoutine(_) => "BeginRoutine",
      AppMessage::SystemActivityChanged(_) => "SystemActivityChanged",
      AppMessage::SetState(_) => "SetState",
      AppMessage::TracerEvent(_) => "TracerEvent",
    }
  }

  /// The type name of the event, state or routine it carries, if it carries one
  pub(crate) fn type_name(&self) -> Option<&'static str> {
    match self {
      AppMessage::EmitEvent(_, event)
      | AppMessage::EmitEventOriginFirst(_, event)
      | AppMessage::EmitEventToOthers(_, event) => Some(event.type_name),
      AppMessage::StartRoutine(start) => Some(start.name),
      AppMessage::SetState(state) => Some(state.name),
      // the first it sends. For a running timer, the run loop looks it up.
      AppMessage::CreateTimer(_, _, _, signals) => signals.first().map(|signal| signal.type_name()),
      _ => None,
    }
  }
}

impl Debug for AppMessage {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      AppMessage::EmitEvent(sender, event) => {
        write!(f, "EmitEvent({:?}, {})", sender, event.type_name)
      }
      AppMessage::EmitEventOriginFirst(origin, event) => {
        write!(
          f,
          "EmitEventOriginFirst({}, {})",
          origin.id, event.type_name
        )
      }
      AppMessage::EmitEventToOthers(handled_by, event) => {
        write!(
          f,
          "EmitEventToOthers({}, {})",
          handled_by.id, event.type_name
        )
      }
      AppMessage::Shutdown(_) => write!(f, "Shutdown"),
      AppMessage::SwitchStateChange(index, state) => {
        write!(f, "SingleSwitchState({}, {:?})", index, state)
      }
      AppMessage::SyncSwitchStates(states) => write!(f, "SwitchStates({:?})", states),
      AppMessage::MachineDisconnected => write!(f, "MachineDisconnected"),
      AppMessage::MachineReconnected(states) => write!(f, "MachineReconnected({:?})", states),
      AppMessage::ConfigChanged(key) => write!(f, "ConfigChanged({})", key),
      AppMessage::DriverModeChange(driver, mode) => {
        write!(f, "DriverModeChange({}, {:?})", driver, mode)
      }
      AppMessage::SpawnSystem(parent, _) => write!(f, "SpawnSystem(parent={})", parent.id),
      AppMessage::SpawnPublicSystem(parent, _) => {
        write!(f, "SpawnPublicSystem(parent={})", parent.id)
      }
      AppMessage::ReplaceSystem(handle, _) => write!(f, "ReplaceSystem({})", handle.id),
      AppMessage::DespawnSystem(handle) => write!(f, "DespawnSystem({})", handle.id),
      AppMessage::ActivateChild(parent, child) => {
        write!(f, "ActivateChild({}, parent={})", child, parent.id)
      }
      AppMessage::DeactivateChild(parent, child) => {
        write!(f, "DeactivateChild({}, parent={})", child, parent.id)
      }
      AppMessage::DespawnChild(parent, child) => {
        write!(f, "DespawnChild({}, parent={})", child, parent.id)
      }
      AppMessage::CreateTimer(handle, timer_id, timer, _signals) => {
        write!(f, "CreateTimer({}:{}, {:?})", handle.id, timer_id, timer)
      }
      AppMessage::CancelTimer(handle, timer_id) => {
        write!(f, "CancelTimer({}:{})", handle.id, timer_id)
      }
      AppMessage::SetTimerPaused(handle, timer_id, paused) => {
        write!(f, "SetTimerPaused({}:{}, {})", handle.id, timer_id, paused)
      }
      AppMessage::StartRoutine(start) => write!(f, "StartRoutine({:?})", start),
      AppMessage::CancelRoutine(handle, routine_id) => {
        write!(f, "CancelRoutine({}:{})", handle.id, routine_id)
      }
      AppMessage::CompleteRoutineStep(handle, type_id) => {
        write!(f, "CompleteRoutineStep({}, {:?})", handle.id, type_id)
      }
      AppMessage::HaltRoutine(handle, type_id) => {
        write!(f, "HaltRoutine({}, {:?})", handle.id, type_id)
      }
      AppMessage::BeginRoutine(type_id) => write!(f, "BeginRoutine({:?})", type_id),
      AppMessage::SystemActivityChanged(handle) => {
        write!(f, "SystemActivityChanged({})", handle.id)
      }
      AppMessage::SetState(state) => write!(f, "SetState({:?})", state),
      // An LED batch holds every changed LED and is sent several times a tick, so for performance simplify it
      AppMessage::TracerEvent(TraceEvent::LedsRGBChange {
        expansion,
        breakout,
        states,
      }) => write!(
        f,
        "TracerEvent(LedsRGBChange {{ expansion: {}, breakout: {:?}, {} leds }})",
        expansion,
        breakout,
        states.len()
      ),
      AppMessage::TracerEvent(event) => write!(f, "TracerEvent({:?})", event),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ShutdownScope {
  /// Shutdown just the framework process
  Process,
  /// Stop the framework and the operating system
  OperatingSystem,
}
