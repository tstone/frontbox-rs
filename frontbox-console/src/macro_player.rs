use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::{Duration, Instant};

use crate::console_hub::ConsoleHub;
use crate::macros::{Macro, MacroAction, MacroStep, Macros};
use crate::protocol::{MacroProgress, MacroStatus, MacroStopped};

/// Plays macros into the app one at a time, in the order they're asked for. It runs on the machine, alongside the
/// console, so a macro keeps its timing however the console's connection is doing, and plays on once it's closed.
pub(crate) struct MacroPlayer {
  hub: ConsoleHub,
  inputs: mpsc::UnboundedReceiver<PlayerInput>,
  /// Names of the macros waiting to play, next first
  queue: VecDeque<String>,
  playing: Option<Playing>,
  /// The last macro that stopped before its end, and why, until one is asked for or they're stopped. It outlasts the
  /// queued macros that play after it, so it's still there to read.
  stopped: Option<MacroStopped>,
}

impl MacroPlayer {
  pub fn new(hub: ConsoleHub, inputs: mpsc::UnboundedReceiver<PlayerInput>) -> Self {
    Self {
      hub,
      inputs,
      queue: VecDeque::new(),
      playing: None,
      stopped: None,
    }
  }

  pub async fn run(mut self) {
    self.publish();
    loop {
      let deadline = self.playing.as_ref().map(|playing| playing.deadline());
      tokio::select! {
        input = self.inputs.recv() => match input {
          Some(input) => self.handle(input).await,
          None => return,
        },
        _ = until(deadline) => self.advance().await,
      }
      self.publish();
    }
  }

  async fn handle(&mut self, input: PlayerInput) {
    match input {
      PlayerInput::Play(name) => {
        log::info!(target: "frontbox::macros", "▶️ Macro '{name}' queued");
        self.stopped = None;
        self.queue.push_back(name);
        self.start_next().await;
      }
      PlayerInput::Stop => {
        self.stopped = None;
        self.stop_all();
      }
      PlayerInput::Observed(observed) => self.observed(observed).await,
    }
  }

  async fn observed(&mut self, observed: Observed) {
    let Some(playing) = &mut self.playing else {
      return;
    };
    playing.seen.push((observed, playing.started));
    if let Phase::Waiting { .. } = playing.phase
      && playing.take_awaited()
    {
      self.next_step().await;
    }
  }

  /// Does what's due: the step whose pause is over, the end of a hit, or a wait that ran out
  async fn advance(&mut self) {
    let Some(playing) = &mut self.playing else {
      return;
    };
    match playing.phase {
      Phase::Pause { .. } => {
        let action = playing.step().action.clone();
        match &action {
          MacroAction::Hit { switch, hold_ms } => match self.hub.switch_by_name(switch) {
            Some((id, initially_closed)) => {
              self.hub.set_switch(id, !initially_closed);
              playing.phase = Phase::Holding {
                switch: id,
                initially_closed,
                until: Instant::now() + Duration::from_millis(*hold_ms),
              };
            }
            None => {
              self
                .stop(format!("There's no switch named '{switch}'"))
                .await
            }
          },
          MacroAction::Close { switch } | MacroAction::Open { switch } => {
            let closed = matches!(action, MacroAction::Close { .. });
            match self.hub.switch_by_name(switch) {
              Some((id, _)) => {
                self.hub.set_switch(id, closed);
                self.next_step().await;
              }
              None => {
                self
                  .stop(format!("There's no switch named '{switch}'"))
                  .await
              }
            }
          }
          MacroAction::WaitForEvent { timeout_ms, .. }
          | MacroAction::WaitForDriver { timeout_ms, .. } => {
            if playing.take_awaited() {
              self.next_step().await;
            } else {
              playing.phase = Phase::Waiting {
                until: Instant::now() + Duration::from_millis(*timeout_ms),
              };
            }
          }
          MacroAction::PlayMacro { name } => {
            // a macro playing one it's already in would never end
            if playing.frames.iter().any(|frame| frame.name == *name) {
              let reason = format!("It plays '{name}', which is already playing it");
              return self.stop(reason).await;
            }
            match read_macro(&self.hub, name).await {
              Ok(definition) if definition.steps.is_empty() => self.next_step().await,
              Ok(definition) => {
                playing.frames.push(Frame {
                  name: name.clone(),
                  definition,
                  at: 0,
                });
                playing.begin_step();
              }
              Err(reason) => self.stop(reason).await,
            }
          }
        }
      }
      Phase::Holding {
        switch,
        initially_closed,
        ..
      } => {
        self.hub.set_switch(switch, initially_closed);
        self.next_step().await;
      }
      Phase::Waiting { .. } => {
        let awaited = match &playing.step().action {
          MacroAction::WaitForEvent { event, timeout_ms } => {
            format!("{event} within {timeout_ms} ms")
          }
          MacroAction::WaitForDriver { driver, timeout_ms } => {
            format!("{driver} to fire within {timeout_ms} ms")
          }
          _ => unreachable!("only a wait waits"),
        };
        self.stop(format!("It waited for {awaited}")).await;
      }
    }
  }

  /// Moves on to the step after this one. After a macro's last step, that's the step after the one that played it, or
  /// the next macro in the queue after the last step of the one asked for.
  async fn next_step(&mut self) {
    let Some(playing) = &mut self.playing else {
      return;
    };
    let finished = loop {
      let frame = playing.frames.last_mut().expect("a macro is playing");
      frame.at += 1;
      if frame.at < frame.definition.steps.len() {
        break false;
      }
      playing.frames.pop();
      if playing.frames.is_empty() {
        break true;
      }
    };
    if !finished {
      playing.begin_step();
      return;
    }
    let name = playing.name.clone();
    log::info!(target: "frontbox::macros", "⏹️ Macro '{name}' played to its end");
    self.playing = None;
    self.start_next().await;
  }

  /// Starts the next macro in the queue, if none is playing. One that can't be read is skipped.
  async fn start_next(&mut self) {
    while self.playing.is_none()
      && let Some(name) = self.queue.pop_front()
    {
      let definition = match read_macro(&self.hub, &name).await {
        Ok(definition) => definition,
        Err(reason) => {
          self.stopped_early(&name, reason);
          continue;
        }
      };
      if definition.steps.is_empty() {
        continue;
      }
      log::info!(target: "frontbox::macros", "▶️ Macro '{name}' playing");
      self.playing = Some(Playing::new(name, definition));
    }
  }

  /// Stops the macro playing before its end, then plays the next
  async fn stop(&mut self, reason: String) {
    if let Some(playing) = self.playing.take() {
      playing.put_back(&self.hub);
      self.stopped_early(&playing.name, reason);
    }
    self.start_next().await;
  }

  /// Stops the macro playing and empties the queue
  fn stop_all(&mut self) {
    self.queue.clear();
    if let Some(playing) = self.playing.take() {
      log::info!(target: "frontbox::macros", "⏹️ Macro '{}' stopped", playing.name);
      playing.put_back(&self.hub);
    }
  }

  fn stopped_early(&mut self, name: &str, reason: String) {
    log::warn!(target: "frontbox::macros", "Macro '{name}' stopped before its end: {reason}");
    self.stopped = Some(MacroStopped {
      name: name.into(),
      reason,
    });
  }

  fn publish(&self) {
    self.hub.set_macro_status(MacroStatus {
      playing: self.playing.as_ref().map(|playing| {
        let asked_for = &playing.frames[0];
        MacroProgress {
          name: playing.name.clone(),
          step: asked_for.at,
          steps: asked_for.definition.steps.len(),
          within: playing.frames[1..]
            .iter()
            .map(|frame| frame.name.clone())
            .collect(),
          waiting: matches!(playing.phase, Phase::Waiting { .. }),
        }
      }),
      queued: self.queue.iter().cloned().collect(),
      stopped: self.stopped.clone(),
    });
  }
}

/// What the console tells the player
pub(crate) enum PlayerInput {
  /// Queue the macro by this name
  Play(String),
  /// Stop the macro playing and empty the queue
  Stop,
  /// Something the app did, which a wait can be for
  Observed(Observed),
}

/// Something the app did, by name, as a wait names it
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Observed {
  /// An event, by its type's short name
  Event(String),
  /// A driver it fired
  DriverFired(String),
}

/// The macro playing, and where it's at
struct Playing {
  /// The macro asked for
  name: String,
  /// The macro asked for, then each macro played by the step in progress of the one before it. The step in progress is
  /// the last one's.
  frames: Vec<Frame>,
  phase: Phase,
  /// How many steps have started, which numbers the one in progress
  started: usize,
  /// What the app did since the step before this one started, each with the number of the step then in progress
  seen: Vec<(Observed, usize)>,
}

impl Playing {
  fn new(name: String, definition: Arc<Macro>) -> Self {
    let mut playing = Self {
      frames: vec![Frame {
        name: name.clone(),
        definition,
        at: 0,
      }],
      name,
      phase: Phase::pause(0),
      started: 0,
      seen: Vec::new(),
    };
    playing.begin_step();
    playing
  }

  /// The step in progress
  fn step(&self) -> &MacroStep {
    let frame = self.frames.last().expect("a macro is playing");
    &frame.definition.steps[frame.at]
  }

  /// Starts the pause before the step that's now in progress
  fn begin_step(&mut self) {
    self.started += 1;
    let started = self.started;
    // what was seen before the step before this one no longer counts
    self.seen.retain(|(_, during)| during + 1 >= started);
    self.phase = Phase::pause(self.step().after_ms);
  }

  fn deadline(&self) -> Instant {
    match self.phase {
      Phase::Pause { until } | Phase::Holding { until, .. } | Phase::Waiting { until } => until,
    }
  }

  /// Whether what the step in progress waits for was seen, using it up so a second wait needs another
  fn take_awaited(&mut self) -> bool {
    let awaited = match &self.step().action {
      MacroAction::WaitForEvent { event, .. } => Observed::Event(event.clone()),
      MacroAction::WaitForDriver { driver, .. } => Observed::DriverFired(driver.clone()),
      _ => return false,
    };
    match self.seen.iter().position(|(seen, _)| *seen == awaited) {
      Some(index) => {
        self.seen.remove(index);
        true
      }
      None => false,
    }
  }

  /// Ends a hit in progress, so a stopped macro doesn't leave a switch held
  fn put_back(&self, hub: &ConsoleHub) {
    if let Phase::Holding {
      switch,
      initially_closed,
      ..
    } = self.phase
    {
      hub.set_switch(switch, initially_closed);
    }
  }
}

/// A macro that's playing, and the step of it in progress
struct Frame {
  name: String,
  definition: Arc<Macro>,
  at: usize,
}

#[derive(Clone, Copy)]
enum Phase {
  /// Pausing before the step, until `until`
  Pause { until: Instant },
  /// A hit holding a switch away from its initial state, until `until`
  Holding {
    switch: usize,
    initially_closed: bool,
    until: Instant,
  },
  /// Waiting for what the step waits for, until it runs out at `until`
  Waiting { until: Instant },
}

impl Phase {
  fn pause(after_ms: u64) -> Self {
    Self::Pause {
      until: Instant::now() + Duration::from_millis(after_ms),
    }
  }
}

/// The macro by this name in the content folder, read off the runtime, or why it can't be played
async fn read_macro(hub: &ConsoleHub, name: &str) -> Result<Arc<Macro>, String> {
  let resources = hub.resources();
  let name = name.to_string();
  match tokio::task::spawn_blocking(move || resources.get::<Macros>(&name)).await {
    Ok(read) => read.map_err(|err| err.to_string()),
    Err(err) => Err(format!("Reading it stopped: {err}")),
  }
}

/// Resolves at `deadline`, or never without one
async fn until(deadline: Option<Instant>) {
  match deadline {
    Some(deadline) => tokio::time::sleep_until(deadline).await,
    None => std::future::pending().await,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use frontbox_core::prelude::Resources;

  const NAP: Duration = Duration::from_millis(60);

  fn wait_for(event: &str, timeout_ms: u64) -> MacroStep {
    MacroStep {
      after_ms: 0,
      action: MacroAction::WaitForEvent {
        event: event.into(),
        timeout_ms,
      },
    }
  }

  fn play(name: &str) -> MacroStep {
    MacroStep {
      after_ms: 0,
      action: MacroAction::PlayMacro { name: name.into() },
    }
  }

  fn steps(steps: Vec<MacroStep>) -> Macro {
    Macro { steps }
  }

  /// A hub with these macros, and a player running on it
  fn player(macros: Vec<(&str, Macro)>) -> (ConsoleHub, mpsc::UnboundedSender<PlayerInput>) {
    let mut resources = Resources::without_folder();
    for (name, definition) in macros {
      resources.add::<Macros>(name, Arc::new(definition));
    }
    let hub = ConsoleHub::new();
    hub.set_resources(Arc::new(resources));
    let (inputs, rx) = mpsc::unbounded_channel();
    hub.set_macro_player(inputs.clone());
    tokio::spawn(MacroPlayer::new(hub.clone(), rx).run());
    (hub, inputs)
  }

  fn seen(event: &str) -> PlayerInput {
    PlayerInput::Observed(Observed::Event(event.into()))
  }

  #[tokio::test]
  async fn a_wait_ends_when_its_event_is_seen() {
    let (hub, player) = player(vec![("a.macro", steps(vec![wait_for("BallSaved", 5000)]))]);

    player.send(PlayerInput::Play("a.macro".into())).unwrap();
    tokio::time::sleep(NAP).await;
    assert!(hub.macro_status().playing.unwrap().waiting);

    player.send(seen("BallSaved")).unwrap();
    tokio::time::sleep(NAP).await;
    let status = hub.macro_status();
    assert!(status.playing.is_none());
    assert!(status.stopped.is_none());
  }

  #[tokio::test]
  async fn an_event_seen_during_the_step_before_counts() {
    let waits = steps(vec![
      wait_for("TurnStarted", 5000),
      wait_for("BallSaved", 5000),
    ]);
    let (hub, player) = player(vec![("a.macro", waits)]);

    player.send(PlayerInput::Play("a.macro".into())).unwrap();
    // both come while the first step waits
    player.send(seen("BallSaved")).unwrap();
    player.send(seen("TurnStarted")).unwrap();
    tokio::time::sleep(NAP).await;
    assert!(hub.macro_status().playing.is_none());
  }

  #[tokio::test]
  async fn a_wait_that_runs_out_stops_its_macro_and_the_next_plays() {
    let (hub, player) = player(vec![
      ("a.macro", steps(vec![wait_for("BallSaved", 10)])),
      ("b.macro", steps(vec![wait_for("Tilted", 5000)])),
    ]);

    player.send(PlayerInput::Play("a.macro".into())).unwrap();
    player.send(PlayerInput::Play("b.macro".into())).unwrap();
    tokio::time::sleep(NAP).await;
    let status = hub.macro_status();
    assert_eq!(status.stopped.unwrap().name, "a.macro");
    assert_eq!(status.playing.unwrap().name, "b.macro");
  }

  #[tokio::test]
  async fn a_step_plays_another_macro_then_carries_on() {
    let (hub, player) = player(vec![
      (
        "outer.macro",
        steps(vec![play("inner.macro"), wait_for("Second", 5000)]),
      ),
      ("inner.macro", steps(vec![wait_for("First", 5000)])),
    ]);

    player
      .send(PlayerInput::Play("outer.macro".into()))
      .unwrap();
    tokio::time::sleep(NAP).await;
    let playing = hub.macro_status().playing.unwrap();
    assert_eq!((playing.name.as_str(), playing.step), ("outer.macro", 0));
    assert_eq!(playing.within, ["inner.macro"]);

    player.send(seen("First")).unwrap();
    tokio::time::sleep(NAP).await;
    let playing = hub.macro_status().playing.unwrap();
    assert_eq!(playing.step, 1);
    assert!(playing.within.is_empty());

    player.send(seen("Second")).unwrap();
    tokio::time::sleep(NAP).await;
    let status = hub.macro_status();
    assert!(status.playing.is_none());
    assert!(status.stopped.is_none());
  }

  #[tokio::test]
  async fn a_macro_that_plays_itself_stops() {
    let (hub, player) = player(vec![
      ("a.macro", steps(vec![play("b.macro")])),
      ("b.macro", steps(vec![play("a.macro")])),
    ]);

    player.send(PlayerInput::Play("a.macro".into())).unwrap();
    tokio::time::sleep(NAP).await;
    let status = hub.macro_status();
    assert!(status.playing.is_none());
    assert!(status.stopped.unwrap().reason.contains("already playing"));
  }

  #[tokio::test]
  async fn stopping_empties_the_queue() {
    let (hub, player) = player(vec![
      ("a.macro", steps(vec![wait_for("Never", 5000)])),
      ("b.macro", steps(vec![wait_for("Never", 5000)])),
    ]);

    player.send(PlayerInput::Play("a.macro".into())).unwrap();
    player.send(PlayerInput::Play("b.macro".into())).unwrap();
    player.send(PlayerInput::Stop).unwrap();
    tokio::time::sleep(NAP).await;
    let status = hub.macro_status();
    assert!(status.playing.is_none());
    assert!(status.queued.is_empty());
  }

  #[tokio::test]
  async fn a_switch_the_machine_lacks_stops_the_macro() {
    let close = MacroStep {
      after_ms: 0,
      action: MacroAction::Close {
        switch: "Nowhere".into(),
      },
    };
    let (hub, player) = player(vec![("a.macro", steps(vec![close]))]);

    player.send(PlayerInput::Play("a.macro".into())).unwrap();
    tokio::time::sleep(NAP).await;
    assert!(
      hub
        .macro_status()
        .stopped
        .unwrap()
        .reason
        .contains("Nowhere")
    );
  }
}
