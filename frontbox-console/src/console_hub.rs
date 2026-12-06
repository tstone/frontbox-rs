use axum::body::Bytes;
use axum::extract::ws::{Message, Utf8Bytes};
use frontbox_core::prelude::app_tracer::{
  ConfigView, DriverState, HandledWork, MusicAuditionRequested, SoundPreviewRequested, StepEnding,
  Trace, TraceEvent, TracerControlEvent,
};
use frontbox_core::prelude::{
  AppPlane, ConfigDomainValue, DEFAULT_LIGHT_RADIUS, Hardware, Resources, Rgb, RoutineCompleted,
  RoutineStarted, SwitchState, SystemDespawned, SystemSpawned,
};
use frontbox_metrics::{BarRange, MetricsCollection, MetricsDb, StoreResult};
use frontbox_pinball::{GameEnding, GameStarting, TurnStarting, configs, dead_switches};
use frontbox_scene::Scene;
use std::any::type_name;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{broadcast, mpsc};

use crate::editor_preview::{MachinePreview, MachineScene};
use crate::macro_player::{Observed, PlayerInput};
use crate::macros::short_name;
use crate::protocol::*;
use crate::tick_loop::{TickLoop, WorkOrigin};
use crate::scene_render::{ResolvedPreviewTrack, PreviewMachine, render_clip, render_scene, shown_scene, with_assets};

const LOG_CAPACITY: usize = 2500;
/// Work whose root (`WorkRecord::root`) is kept, for the work it causes to find. A cause is handled soon before what it
/// causes, so only the latest are needed.
const WORK_ROOTS_KEPT: usize = 8192;
/// Records of work the run loop handled, kept apart from the log. Ticks alone add one for each tick.
const HANDLED_WORK_CAPACITY: usize = 5000;
/// Records of work sent to clients (`Snapshot::work`). Mirrored in `web/src/state/reactions.ts`.
const WORK_LOG_CAPACITY: usize = 5000;
const RECENT_EVENTS_PER_SYSTEM: usize = 10;
/// Mirrored in `web/src/state/console.ts`
const RECENT_STATUSES_PER_SYSTEM: usize = 10;
/// Entries kept in each system's history. Mirrored in `web/src/state/console.ts`.
const HISTORY_PER_SYSTEM: usize = 300;
/// Despawned systems kept to look back at, latest first. Mirrored in `web/src/state/console.ts`.
const DESPAWNED_KEPT: usize = 50;

/// Messages buffered per client for events and other state. A client further behind than this gets everything again.
const BROADCAST_CAPACITY: usize = 1024;
/// LED updates buffered per client. LEDs are display-only and change constantly, so a client that falls behind skips
/// them (and is sent the current colors) rather than holding up anything else.
const LED_BROADCAST_CAPACITY: usize = 4;
/// Display frames buffered per client. Each is a whole frame, so one that falls behind is sent the newest of each.
const DISPLAY_BROADCAST_CAPACITY: usize = 4;

#[derive(Clone)]
pub(crate) struct ConsoleHub {
  state: Arc<Mutex<HubState>>,
  tx: broadcast::Sender<Utf8Bytes>,
  leds_tx: broadcast::Sender<Utf8Bytes>,
  displays_tx: broadcast::Sender<Bytes>,
}

impl ConsoleHub {
  pub fn new() -> Self {
    let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
    let (leds_tx, _) = broadcast::channel(LED_BROADCAST_CAPACITY);
    let (displays_tx, _) = broadcast::channel(DISPLAY_BROADCAST_CAPACITY);
    Self {
      state: Arc::new(Mutex::new(HubState {
        snapshot: Snapshot {
          clear_on_game_start: true,
          ..Snapshot::default()
        },
        started: Instant::now(),
        next_seq: 0,
        handled_work: VecDeque::new(),
        tick_loop: TickLoop::new(),
        work_roots: HashMap::new(),
        work_roots_order: VecDeque::new(),
        plane_images: Vec::new(),
        light_radius: DEFAULT_LIGHT_RADIUS,
        resources: Arc::default(),
        control: None,
        metrics: None,
        led_names: HashMap::new(),
        pending_leds: BTreeMap::new(),
        display_frames: Vec::new(),
        machine_preview: None,
        machine_scene: None,
        player: None,
      })),
      tx,
      leds_tx,
      displays_tx,
    }
  }

  pub fn subscribe(&self) -> Option<Subscription> {
    let state = self.state.lock().unwrap();
    let init = serialize(&ServerMessage::Init(state.snapshot.clone()))?;
    Some(Subscription {
      init,
      events: self.tx.subscribe(),
      leds: self.leds_tx.subscribe(),
      displays: self.displays_tx.subscribe(),
    })
  }

  pub fn all_leds(&self) -> Option<Utf8Bytes> {
    let state = self.state.lock().unwrap();
    serialize(&ServerMessage::Leds(LedColors {
      colors: state.snapshot.led_colors.clone(),
    }))
  }

  /// Called before any client connects, so nothing is broadcast
  pub fn set_planes(&self, planes: &[AppPlane]) {
    let mut state = self.state.lock().unwrap();
    state.snapshot.planes = planes
      .iter()
      .enumerate()
      .map(|(index, AppPlane { plane, code })| {
        let (origin, rotation) = plane.world_transform();
        PlaneView {
          name: plane.name.to_string(),
          origin: origin.to_array(),
          rotation: rotation.to_array(),
          extent: plane.extent.to_array(),
          corners: plane
            .corners()
            .iter()
            .map(|corner| corner.to_array())
            .collect(),
          image: plane
            .image
            .as_ref()
            .map(|_| format!("/planes/{index}/image")),
          code: code.map(str::to_string),
        }
      })
      .collect();
    state.plane_images = planes.iter().map(|p| p.plane.image.clone()).collect();
  }

  pub fn set_control(&self, control: mpsc::UnboundedSender<TracerControlEvent>) {
    self.state.lock().unwrap().control = Some(control);
  }

  /// Close or open a switch in the app, as if it were pressed on the machine. The change shows up for clients when the
  /// app traces it back, like any other switch change.
  pub fn set_switch(&self, switch_id: usize, closed: bool) {
    let state = self.state.lock().unwrap();
    let known = state
      .snapshot
      .hardware
      .as_ref()
      .is_some_and(|hw| hw.switches.by_id(&switch_id).is_some());
    if !known {
      log::warn!(target: "frontbox::console", "Ignoring a request to set unknown switch {switch_id}");
      return;
    }
    let Some(control) = &state.control else {
      return;
    };
    let _ = control.send(switch_control(switch_id, closed));
  }

  /// The id of the switch by this name, and whether it's closed in its initial state
  pub fn switch_by_name(&self, name: &str) -> Option<(usize, bool)> {
    let state = self.state.lock().unwrap();
    let switches = &state.snapshot.hardware.as_ref()?.switches;
    let id = switches.by_name(name)?.id;
    let initially_closed = switches.initial_state(id) == Some(SwitchState::Closed);
    Some((id, initially_closed))
  }

  pub fn set_macro_player(&self, player: mpsc::UnboundedSender<PlayerInput>) {
    self.state.lock().unwrap().player = Some(player);
  }

  /// Passes something on to the macro player, if the console has started
  pub fn tell_macro_player(&self, input: PlayerInput) {
    if let Some(player) = &self.state.lock().unwrap().player {
      let _ = player.send(input);
    }
  }

  /// Keeps what the macro player is doing for clients that connect, and tells those connected
  pub fn set_macro_status(&self, status: MacroStatus) {
    let mut state = self.state.lock().unwrap();
    if let Some(message) = serialize(&ServerMessage::Macros(status.clone())) {
      let _ = self.tx.send(message);
    }
    state.snapshot.macros = status;
  }

  #[cfg(test)]
  pub fn macro_status(&self) -> MacroStatus {
    self.state.lock().unwrap().snapshot.macros.clone()
  }

  /// Whether the switch is closed in its initial state. Open for a switch with none, or one that isn't known.
  pub fn initially_closed(&self, switch_id: usize) -> bool {
    let state = self.state.lock().unwrap();
    state
      .snapshot
      .hardware
      .as_ref()
      .and_then(|hw| hw.switches.initial_state(switch_id))
      .is_some_and(|initial| initial == SwitchState::Closed)
  }

  /// Set an operator config in the app. The new value shows up for clients when the app traces it back.
  pub fn set_config(&self, key: String, value: ConfigDomainValue) {
    let state = self.state.lock().unwrap();
    if !state.snapshot.configs.contains_key(key.as_str()) {
      log::warn!(target: "frontbox::console", "Ignoring a request to set unknown config '{key}'");
      return;
    }
    let Some(control) = &state.control else {
      return;
    };
    let _ = control.send(TracerControlEvent::SetConfig { key, value });
  }

  /// Play a sound from the content folder in the app, as `request` says
  pub fn play_sound(&self, request: SoundPreviewRequested) {
    let state = self.state.lock().unwrap();
    let Some(control) = &state.control else {
      return;
    };
    let _ = control.send(TracerControlEvent::PlaySound(request));
  }

  /// Play a music track in the app from a time, over its music, or stop the one played this way with `None`
  pub fn audition_music(&self, request: Option<MusicAuditionRequested>) {
    let state = self.state.lock().unwrap();
    let Some(control) = &state.control else {
      return;
    };
    let _ = control.send(match request {
      Some(request) => TracerControlEvent::AuditionMusic(request),
      None => TracerControlEvent::EndAudition,
    });
  }

  /// Read every power filter board in the app now. What they report comes back in the `PowerFilters` state.
  pub fn read_power_filters(&self) {
    let state = self.state.lock().unwrap();
    if let Some(control) = &state.control {
      let _ = control.send(TracerControlEvent::ReadPowerFilters);
    }
  }

  pub fn set_metrics(&self, metrics: Option<MetricsDb>) {
    self.state.lock().unwrap().metrics = metrics;
  }

  /// Runs off the runtime, so a large render only holds up the client that asked
  pub async fn render_scene(
    &self,
    source: SceneSource,
    size: SceneSize,
    time: f32,
    cycle: Option<u32>,
    reference: Option<ReferenceScene>,
    seed: u32,
    music: Option<PreviewTrack>,
  ) -> Option<Utf8Bytes> {
    let machine = self.preview_machine();
    let resources = self.resources();
    let message = match tokio::task::spawn_blocking(move || {
      render_scene(
        source, size, machine, resources, time, cycle, reference, seed, music,
      )
    })
    .await
    {
      Ok(Ok(rendered)) => ServerMessage::SceneRendered(rendered),
      Ok(Err(error)) => ServerMessage::SceneRenderFailed { error },
      Err(err) => {
        log::error!(target: "frontbox::console", "Scene render stopped: {err}");
        return None;
      }
    };
    serialize(&message)
  }

  /// Runs off the runtime, and has a message ready for the client whichever way it goes
  pub async fn render_clip(
    &self,
    id: u32,
    source: SceneSource,
    size: SceneSize,
    cycle: u32,
    reference: Option<ReferenceScene>,
    seed: u32,
    music: Option<PreviewTrack>,
  ) -> Option<Message> {
    let machine = self.preview_machine();
    let failed =
      |error: String| serialize(&ServerMessage::SceneClipFailed { id, error }).map(Message::Text);
    let resources = self.resources();
    match tokio::task::spawn_blocking(move || {
      render_clip(id, source, size, machine, resources, cycle, reference, seed, music)
    })
    .await
    {
      Ok(Ok(clip)) => Some(Message::Binary([&[BINARY_CLIP][..], &clip].concat().into())),
      Ok(Err(error)) => failed(error),
      Err(err) => {
        log::error!(target: "frontbox::console", "Scene clip stopped: {err}");
        failed("The clip stopped rendering".into())
      }
    }
  }

  /// Has the machine show a moment of a scene, for `EditorPreviewSystem` to take. Only the newest waits. Reading the
  /// scene's assets runs off the runtime. A scene that can't be drawn changes nothing, as the editor says why. With
  /// `music`, the scene follows that track, played along from its start, and the machine plays it while it plays.
  pub async fn show_on_machine(
    &self,
    source: SceneSource,
    time: f32,
    cycle: Option<u32>,
    seed: u32,
    playing: bool,
    music: Option<PreviewTrack>,
  ) {
    let resources = self.resources();
    let last = self.state.lock().unwrap().machine_scene.clone();
    let read = tokio::task::spawn_blocking(move || {
      let (scene, ron) = shown_scene(source)?;
      let music = ResolvedPreviewTrack::load(music, &resources);
      match last {
        Some((last_ron, scene)) if last_ron == ron => Ok((ron, scene, music)),
        _ => Ok((ron, Arc::new(with_assets(scene, &resources)?), music)),
      }
    });
    let (ron, scene, music) = match read.await {
      Ok(Ok(read)) => read,
      Ok(Err::<_, String>(error)) => {
        log::debug!(target: "frontbox::console", "A scene can't be shown on the machine: {error}");
        return;
      }
      Err(err) => {
        log::error!(target: "frontbox::console", "Reading a scene to show on the machine stopped: {err}");
        return;
      }
    };
    // out of a play, the editor shows a cycle partway through the scene
    let time = scene
      .timing
      .map_or(time, |timing| timing.cycle_time(cycle.unwrap_or(1), time));
    let mut state = self.state.lock().unwrap();
    state.machine_scene = Some((ron, scene.clone()));
    state.machine_preview = Some(MachinePreview::Show(MachineScene {
      scene,
      time,
      playing,
      seed,
      preview_track: music,
    }));
  }

  /// Has the machine show nothing in place of the scene from `show_on_machine`
  pub fn clear_machine_preview(&self) {
    self.state.lock().unwrap().machine_preview = Some(MachinePreview::Clear);
  }

  /// What the scene editor asked the machine to show since the last call
  pub(crate) fn take_machine_preview(&self) -> Option<MachinePreview> {
    self.state.lock().unwrap().machine_preview.take()
  }

  pub fn set_light_radius(&self, radius: f32) {
    self.state.lock().unwrap().light_radius = radius;
  }

  /// Uses the app's resources
  pub fn set_resources(&self, resources: Arc<Resources>) {
    if let Some(path) = resources.root()
      && !path.is_dir()
    {
      log::warn!(target: "frontbox::console", "Content folder {} isn't there yet", path.display());
    }
    self.state.lock().unwrap().resources = resources;
  }

  /// The app's resources, where scenes and their images, fonts, and sounds come from. Until `AppTracer::init`, it's an
  /// empty one.
  pub fn resources(&self) -> Arc<Resources> {
    self.state.lock().unwrap().resources.clone()
  }

  fn preview_machine(&self) -> PreviewMachine {
    let state = self.state.lock().unwrap();
    let lights = state
      .snapshot
      .hardware
      .as_ref()
      .map(|hardware| hardware.lights.clone())
      .unwrap_or_default();
    let displays = state.snapshot.displays.iter().map(|display| {
      (
        display.name.clone(),
        (display.width as usize, display.height as usize),
      )
    });
    PreviewMachine {
      lights,
      radius: state.light_radius,
      displays: displays.collect(),
    }
  }

  /// Every counter's total and the dead switches, read from the metrics database off the async runtime, as a message
  /// for one client
  pub async fn metric_totals(&self) -> Option<Utf8Bytes> {
    let (db, switches, needed_games) = {
      let state = self.state.lock().unwrap();
      let switches = state
        .snapshot
        .hardware
        .as_ref()
        .map(|hardware| hardware.switches.clone());
      // the operator's setting once the app has used it, and the default until then
      let key = configs::DEAD_SWITCH_GAMES.display().key;
      let needed_games = match state.snapshot.configs.get(key).map(|config| &config.value) {
        Some(ConfigDomainValue::Int(games)) => *games as u32,
        _ => configs::DEAD_SWITCH_GAMES.default() as u32,
      };
      (state.metrics.clone(), switches, needed_games)
    };
    let totals = match db {
      None => MetricTotals {
        stored: false,
        counters: Vec::new(),
        dead_switches: None,
        machine_time: now_millis(),
        last_written: None,
      },
      Some(db) => match tokio::task::spawn_blocking(move || -> StoreResult<_> {
        let counters = db.totals()?;
        let last_written = db.last_written()?;
        let dead = switches.and_then(|switches| {
          let metrics = MetricsCollection::default();
          metrics.read_from(db);
          let dead = dead_switches(&switches, needed_games, &metrics).ok()?;
          Some(DeadSwitchList {
            needed_games: dead.needed_games,
            games: dead.games,
            switches: dead
              .switches
              .iter()
              .map(|switch| DeadSwitchRow {
                name: switch.name.clone(),
                since_hit: dead.games_since_hit_text(switch),
              })
              .collect(),
          })
        });
        Ok((counters, dead, last_written))
      })
      .await
      {
        Ok(Ok((counters, dead_switches, last_written))) => MetricTotals {
          stored: true,
          counters,
          dead_switches,
          machine_time: now_millis(),
          last_written,
        },
        Ok(Err(err)) => {
          log::error!(target: "frontbox::console", "Unable to read metric totals: {err}");
          return None;
        }
        Err(err) => {
          log::error!(target: "frontbox::console", "Reading metric totals panicked: {err}");
          return None;
        }
      },
    };
    serialize(&ServerMessage::MetricTotals(totals))
  }

  /// Counters' counts summed into bars, read from the metrics database off the async runtime, as a message for one
  /// client
  pub async fn metric_bars(
    &self,
    request: u32,
    metrics: Vec<String>,
    range: BarRange,
    fine: bool,
    previous: bool,
  ) -> Option<Utf8Bytes> {
    let db = self.state.lock().unwrap().metrics.clone();
    let bars = match db {
      None => None,
      Some(db) => {
        let read = tokio::task::spawn_blocking(move || {
          let metrics: Vec<&str> = metrics.iter().map(String::as_str).collect();
          match previous {
            true => db.previous_bars(&metrics, range, fine),
            false => db.bars(&metrics, range, fine),
          }
        })
        .await;
        match read {
          Ok(Ok(bars)) => Some(bars),
          Ok(Err(err)) => {
            log::error!(target: "frontbox::console", "Unable to read metric bars: {err}");
            None
          }
          Err(err) => {
            log::error!(target: "frontbox::console", "Reading metric bars panicked: {err}");
            None
          }
        }
      }
    };
    serialize(&ServerMessage::MetricBars(MetricBarsReply {
      request,
      bars,
    }))
  }

  pub fn plane_image(&self, index: usize) -> Option<PathBuf> {
    let state = self.state.lock().unwrap();
    state.plane_images.get(index).cloned().flatten()
  }

  pub fn set_hardware(&self, hardware: Hardware) {
    let mut state = self.state.lock().unwrap();
    state.led_names = hardware
      .lights
      .values()
      .filter_map(|led| {
        let address = led.address.led()?;
        Some((
          (
            address.exp.board_address,
            address.exp.breakout,
            address.index,
          ),
          led.name.clone(),
        ))
      })
      .collect();
    state.snapshot.hardware = Some(hardware);
    // hardware only arrives once at boot, so just have clients start over
    if let Some(init) = serialize(&ServerMessage::Init(state.snapshot.clone())) {
      let _ = self.tx.send(init);
    }
  }

  /// Called on a timer by the tracer
  pub fn flush_leds(&self) {
    let mut state = self.state.lock().unwrap();
    if state.pending_leds.is_empty() {
      return;
    }
    let colors = std::mem::take(&mut state.pending_leds);
    if let Some(message) = serialize(&ServerMessage::Leds(LedColors { colors })) {
      // no receivers is fine: LED updates are only for clients connected right now
      let _ = self.leds_tx.send(message);
    }
  }

  /// Adds a display for clients to show, and gives its place in `Snapshot::displays`. Clients start over to learn of it.
  pub fn add_display(&self, view: DisplayView) -> usize {
    let mut state = self.state.lock().unwrap();
    state.snapshot.displays.push(view);
    state.display_frames.push(DisplayFrame {
      latest: None,
      pending: false,
    });
    if let Some(init) = serialize(&ServerMessage::Init(state.snapshot.clone())) {
      let _ = self.tx.send(init);
    }
    state.snapshot.displays.len() - 1
  }

  /// Keeps a display's newest frame, for `flush_displays` to send
  pub fn set_display_frame(&self, display: usize, frame: &[image::Rgb<u8>]) {
    let mut message = Vec::with_capacity(2 + frame.len() * 3);
    message.extend([BINARY_DISPLAY_FRAME, display as u8]);
    message.extend(frame.iter().flat_map(|pixel| pixel.0));
    let mut state = self.state.lock().unwrap();
    // drawn by the tick being handled, whose record comes next
    let state = &mut *state;
    if let Some(view) = state.snapshot.displays.get(display) {
      state.tick_loop.display_drawn(&view.name);
    }
    if let Some(feed) = state.display_frames.get_mut(display) {
      *feed = DisplayFrame {
        latest: Some(message.into()),
        pending: true,
      };
    }
  }

  /// Every display's newest frame, for a client that's just connected or fell behind
  pub fn display_frames(&self) -> Vec<Bytes> {
    let state = self.state.lock().unwrap();
    state
      .display_frames
      .iter()
      .filter_map(|feed| feed.latest.clone())
      .collect()
  }

  /// Called on a timer by the tracer
  pub fn flush_displays(&self) {
    let mut state = self.state.lock().unwrap();
    for feed in state.display_frames.iter_mut().filter(|feed| feed.pending) {
      feed.pending = false;
      if let Some(frame) = &feed.latest {
        // no receivers is fine: frames are only for clients connected right now
        let _ = self.displays_tx.send(frame.clone());
      }
    }
  }

  /// Keep the record of work the app's run loop handled, in its own ring, and send it to clients. Ticks aren't sent:
  /// they go into the tick loop's shape (`TickLoop`), as does work a tick caused that changed nothing. Work a tick
  /// caused that changed something is sent, marked as on a tick.
  pub fn record_work(&self, work: HandledWork) {
    let mut guard = self.state.lock().unwrap();
    let state = &mut *guard;
    if state.handled_work.len() >= HANDLED_WORK_CAPACITY {
      state.handled_work.pop_front();
    }
    state.handled_work.push_back(work.clone());

    let now_ms = state.started.elapsed().as_millis() as u64;
    let origin = state.tick_loop.work_handled(&work, now_ms);
    self.send_tick_loop_change(state);
    if origin == WorkOrigin::Tick {
      return;
    }
    // work a tick caused is a root of its own, as ticks aren't sent
    let root = match work.cause {
      Some(cause) if origin == WorkOrigin::Other => {
        state.work_roots.get(&cause).copied().unwrap_or(work.id)
      }
      _ => work.id,
    };
    state.remember_root(work.id, root);
    if origin == WorkOrigin::TickNoChange {
      return;
    }
    let record = WorkRecord {
      id: work.id,
      cause: work.cause,
      by: work.by,
      scheduled_by: work.scheduled_by,
      on_tick: origin == WorkOrigin::TickChange,
      root,
      label: work.label,
      type_name: work.type_name,
      at_ms: state.started.elapsed().as_millis() as u64,
      game: state.snapshot.game.clone(),
      loop_us: work.loop_us,
      duration_us: work.duration_us,
      queue_depth: work.queue_depth,
      skipped: work.skipped,
    };
    self.send_work(state, record);
  }

  /// Sends the tick loop's shape, if its members have changed. Not its series, which clients add to from `TickStats`.
  fn send_tick_loop_change(&self, state: &mut HubState) {
    let now_ms = state.started.elapsed().as_millis() as u64;
    if let Some(view) = state.tick_loop.take_change(now_ms) {
      let sent = TickLoopView {
        series: Vec::new(),
        ..view.clone()
      };
      if let Some(message) = serialize(&ServerMessage::TickLoop(sent)) {
        let _ = self.tx.send(message);
      }
      state.snapshot.tick_loop = view;
    }
  }

  /// Called about once a second by the tracer: sends the tick loop's rates and durations, if it ticked since the last
  pub fn flush_tick_stats(&self) {
    let mut state = self.state.lock().unwrap();
    let Some(stats) = state.tick_loop.take_stats() else {
      return;
    };
    if let Some(message) = serialize(&ServerMessage::TickStats(stats)) {
      let _ = self.tx.send(message);
    }
    state.snapshot.tick_loop = state.tick_loop.view();
  }

  fn send_work(&self, state: &mut HubState, record: WorkRecord) {
    if let Some(message) = serialize(&ServerMessage::Work(record.clone())) {
      // no receivers is fine; nobody has the page open
      let _ = self.tx.send(message);
    }
    let work = &mut state.snapshot.work;
    if work.len() >= WORK_LOG_CAPACITY {
      work.pop_front();
    }
    work.push_back(record);
  }

  pub fn ingest(&self, trace: impl Into<Trace>) {
    let Trace {
      work,
      system,
      loop_us,
      event,
    } = trace.into();
    if is_redundant(&event) {
      return;
    }

    let mut guard = self.state.lock().unwrap();
    // reborrow so fields of the state can be borrowed separately
    let state = &mut *guard;

    // what a tick did counts toward the tick loop's shape, LED changes included
    if let Some(work) = work {
      state.tick_loop.trace(work, system, &event, &state.snapshot);
      self.send_tick_loop_change(state);
    }

    // LEDs change many times a second, in batches. They're current state, not history: keep the latest color and
    // let `flush_leds` send what changed at a steady rate, rather than logging and broadcasting every batch.
    if let TraceEvent::LedsRGBChange {
      expansion,
      breakout,
      states,
    } = &event
    {
      for (index, color) in states {
        if let Some(name) = state.led_names.get(&(*expansion, *breakout, *index)) {
          state.snapshot.led_colors.insert(name.clone(), *color);
          state.pending_leds.insert(name.clone(), *color);
        }
      }
      return;
    }

    // Configs are current state too: kept in the snapshot and sent on, not logged. Their changes are already logged
    // as `ConfigChanged` events.
    let event = match event {
      TraceEvent::ConfigsInUse { configs } => return self.update_configs(state, configs),
      TraceEvent::ConfigChange { config } => return self.update_configs(state, vec![config]),
      event => event,
    };

    // the macro player hears what a wait can be for
    if let Some(player) = &state.player
      && let Some(observed) = observed(&event, state.snapshot.hardware.as_ref())
    {
      let _ = player.send(PlayerInput::Observed(observed));
    }

    let transition = GameTransition::from_event(&event);
    let game = &mut state.snapshot.game;
    match transition {
      Some(GameTransition::Started) => *game = Some(GameState::default()),
      Some(GameTransition::TurnStarting { player, turn }) => {
        let game = game.get_or_insert_default();
        game.player = Some(player);
        game.turn = Some(turn);
      }
      Some(GameTransition::Ended) | None => {}
    }

    let record = TraceRecord {
      seq: state.next_seq,
      at_ms: state.started.elapsed().as_millis() as u64,
      // the end of a game is still tagged with the game it ended
      game: state.snapshot.game.clone(),
      event,
      work,
      system,
      loop_us,
    };
    state.next_seq += 1;

    // Game starts and ends reset clients with a fresh `Init` so that game tracking only has to
    // live here. A start can also clear the history, for a fresh look at the new game.
    let message = match transition {
      Some(GameTransition::Started) => {
        if state.snapshot.clear_on_game_start {
          state.clear_history(record.at_ms);
        }
        apply(&mut state.snapshot, &record);
        ServerMessage::Init(state.snapshot.clone())
      }
      Some(GameTransition::Ended) => {
        apply(&mut state.snapshot, &record);
        state.snapshot.game = None;
        ServerMessage::Init(state.snapshot.clone())
      }
      _ => {
        apply(&mut state.snapshot, &record);
        ServerMessage::Trace(record)
      }
    };

    if let Some(message) = serialize(&message) {
      // no receivers is fine; nobody has the page open
      let _ = self.tx.send(message);
    }
  }

  /// Clears the log, the work the run loop handled, systems' histories, and despawned systems, for a fresh look at what
  /// happens next. What's current is kept: running systems, their latest status, routines, states, switches, and
  /// configs.
  pub fn clear_history(&self) {
    let mut state = self.state.lock().unwrap();
    let at_ms = state.started.elapsed().as_millis() as u64;
    state.clear_history(at_ms);
    self.send_init(&state);
  }

  pub fn set_clear_on_game_start(&self, clear: bool) {
    let mut state = self.state.lock().unwrap();
    state.snapshot.clear_on_game_start = clear;
    self.send_init(&state);
  }

  /// Everything the console has, as pretty JSON to look over away from the machine. Serialized off the lock, as it
  /// can be a few megabytes.
  pub fn export(&self) -> Option<String> {
    let (snapshot, console_ms, handled_work) = {
      let state = self.state.lock().unwrap();
      (
        state.snapshot.clone(),
        state.started.elapsed().as_millis() as u64,
        state.handled_work.clone(),
      )
    };
    let export = Export {
      exported_at: humantime::format_rfc3339_seconds(std::time::SystemTime::now()).to_string(),
      console_ms,
      snapshot,
      handled_work,
    };
    match serde_json::to_string_pretty(&export) {
      Ok(json) => Some(json),
      Err(err) => {
        log::error!(target: "frontbox::console", "Unable to serialize the console export: {err}");
        None
      }
    }
  }

  fn send_init(&self, state: &HubState) {
    if let Some(init) = serialize(&ServerMessage::Init(state.snapshot.clone())) {
      let _ = self.tx.send(init);
    }
  }

  fn update_configs(&self, state: &mut HubState, configs: Vec<ConfigView>) {
    for config in &configs {
      state.snapshot.configs.insert(config.key, config.clone());
    }
    if let Some(message) = serialize(&ServerMessage::Configs(ConfigList { configs })) {
      let _ = self.tx.send(message);
    }
  }
}

/// The framework also emits spawn/despawn events for systems to react to. The trace variants for
/// the same thing carry more (the system name), so the bus copies would only duplicate log rows.
///
/// A timer firing is work of its own, whose record names the system, the event it sent, and the work that started the
/// timer, so its `TimerFired` trace would only add a message for every firing.
fn is_redundant(event: &TraceEvent) -> bool {
  match event {
    TraceEvent::Event {
      type_name: name, ..
    } => *name == type_name::<SystemSpawned>() || *name == type_name::<SystemDespawned>(),
    TraceEvent::TimerFired { .. } => true,
    _ => false,
  }
}

/// The machine's clock, in milliseconds since the Unix epoch
fn now_millis() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |since| since.as_millis() as u64)
}

/// What a macro's wait can be for in a trace: an event, or a driver the app fired or turned on
fn observed(event: &TraceEvent, hardware: Option<&Hardware>) -> Option<Observed> {
  match event {
    TraceEvent::Event { type_name, .. } => Some(Observed::Event(short_name(type_name))),
    TraceEvent::DriverStateChange {
      driver_id,
      state: DriverState::Fired | DriverState::On,
    } => {
      let driver = hardware?.drivers.by_id(driver_id)?;
      Some(Observed::DriverFired(driver.name.into()))
    }
    _ => None,
  }
}

/// Changes to the game in progress, recognized from `frontbox-pinball` events
#[derive(Clone, Copy)]
enum GameTransition {
  Started,
  TurnStarting { player: u8, turn: u8 },
  Ended,
}

impl GameTransition {
  fn from_event(event: &TraceEvent) -> Option<Self> {
    let TraceEvent::Event {
      type_name: name,
      event,
      ..
    } = event
    else {
      return None;
    };

    if *name == type_name::<RoutineStarted<GameStarting>>() {
      Some(Self::Started)
    } else if *name == type_name::<RoutineCompleted<GameEnding>>() {
      Some(Self::Ended)
    } else if *name == type_name::<RoutineStarted<TurnStarting>>() {
      let field = |name: &str| {
        event
          .as_ref()
          .and_then(|body| body.get("routine"))
          .and_then(|routine| routine.get(name))
          .and_then(|value| value.as_u64())
          .map(|value| value as u8)
      };
      Some(Self::TurnStarting {
        player: field("player")?,
        turn: field("turn")?,
      })
    } else {
      None
    }
  }
}

/// Mirror of the reducer in `web/src/state/console.ts`. Game tracking is not mirrored; see `ingest`.
fn apply(snapshot: &mut Snapshot, record: &TraceRecord) {
  let systems = &mut snapshot.systems;
  let at_ms = record.at_ms;
  match &record.event {
    TraceEvent::StateChange { name, value } => {
      match value {
        Some(value) => snapshot.states.insert(name, value.clone()),
        None => snapshot.states.remove(name),
      };
      // not logged: the `StateChanged` event it comes with is
      return;
    }
    TraceEvent::SlotChange {
      name,
      holder,
      previous,
    } => {
      snapshot.slots.insert(
        name,
        SlotView {
          holder: *holder,
          previous: previous.clone(),
        },
      );
      // not logged: the `SlotChanged` event it comes with is, when it changed hands
      return;
    }
    TraceEvent::SystemSpawned {
      id,
      name,
      parent,
      active,
      group,
      public,
      description,
    } => systems.push(System {
      id: *id,
      name,
      parent: *parent,
      active: *active,
      group: *group,
      public: *public,
      description: *description,
      dependencies: Vec::new(),
      spawned_ms: at_ms,
      despawned_ms: None,
      history: VecDeque::from([HistoryEntry::Spawned {
        at_ms,
        active: *active,
      }]),
      recent_events: VecDeque::new(),
      recent_statuses: VecDeque::new(),
    }),
    // its children are despawned with it, each traced on its own
    TraceEvent::SystemDespawned { id, cause } => {
      if let Some(system) = running(systems, *id) {
        system.despawned_ms = Some(at_ms);
        system.active = false;
        end_open_steps(system, at_ms, StepEnding::Stopped);
        push_history(
          system,
          HistoryEntry::Despawned {
            at_ms,
            cause: *cause,
          },
        );
      }
      forget_old_despawned(systems);
    }
    TraceEvent::SystemDependenciesChecked { id, dependencies } => {
      if let Some(system) = running(systems, *id) {
        system.dependencies = dependencies.clone();
      }
    }
    TraceEvent::SystemActiveStateChange { id, active, cause } => {
      if let Some(system) = running(systems, *id) {
        system.active = *active;
        push_history(
          system,
          HistoryEntry::ActivityChanged {
            at_ms,
            seq: record.seq,
            active: *active,
            cause: *cause,
          },
        );
      }
    }
    TraceEvent::SwitchStateChange { switch_id, state } => {
      snapshot.switches.insert(*switch_id, state.clone());
    }
    TraceEvent::DriverStateChange { driver_id, state } => {
      snapshot.drivers.insert(*driver_id, state.clone());
    }
    TraceEvent::DriverModeChange { driver_id, mode } => {
      snapshot.driver_modes.insert(*driver_id, mode.clone());
    }
    TraceEvent::Event {
      sender: Some(sender),
      type_name,
      ..
    } => {
      if let Some(system) = running(systems, *sender) {
        if system.recent_events.len() >= RECENT_EVENTS_PER_SYSTEM {
          system.recent_events.pop_front();
        }
        system.recent_events.push_back(record.clone());
        push_history(
          system,
          HistoryEntry::Emitted {
            at_ms,
            seq: record.seq,
            event: type_name,
          },
        );
      }
    }
    TraceEvent::Event { .. } => {}
    TraceEvent::SystemStatusReported { id, .. } => {
      if let Some(system) = running(systems, *id) {
        if system.recent_statuses.len() >= RECENT_STATUSES_PER_SYSTEM {
          system.recent_statuses.pop_front();
        }
        system.recent_statuses.push_back(record.clone());
        push_history(
          system,
          HistoryEntry::StatusReported {
            at_ms,
            seq: record.seq,
          },
        );
      }
    }
    TraceEvent::RoutineStarted { routine, origin } => snapshot.routines.push(RoutineProgress {
      routine,
      origin: *origin,
      current: None,
    }),
    TraceEvent::RoutineStep {
      routine,
      participant,
    } => {
      if let Some(progress) = snapshot.routines.iter_mut().find(|r| r.routine == *routine) {
        progress.current = Some(*participant);
      }
      if let Some(system) = running(systems, *participant) {
        push_history(
          system,
          HistoryEntry::RoutineStep {
            routine,
            started_ms: at_ms,
            ended_ms: None,
            ending: None,
          },
        );
      }
    }
    TraceEvent::RoutineStepEnded {
      routine,
      participant,
      ending,
    } => {
      if let Some(system) = systems.iter_mut().find(|s| s.id == *participant) {
        let open = system
          .history
          .iter_mut()
          .rev()
          .find_map(|entry| match entry {
            HistoryEntry::RoutineStep {
              routine: step_routine,
              ended_ms,
              ending,
              ..
            } if step_routine == routine && ended_ms.is_none() => Some((ended_ms, ending)),
            _ => None,
          });
        if let Some((ended_ms, step_ending)) = open {
          *ended_ms = Some(at_ms);
          *step_ending = Some(*ending);
        }
      }
    }
    // paused once the step in progress is over, and a halt ends it, so no one holds it
    TraceEvent::RoutinePaused { routine } | TraceEvent::RoutineHalted { routine, .. } => {
      if let Some(progress) = snapshot.routines.iter_mut().find(|r| r.routine == *routine) {
        progress.current = None;
      }
    }
    TraceEvent::RoutineCompleted { routine, .. } | TraceEvent::RoutineAbandoned { routine, .. } => {
      snapshot.routines.retain(|r| r.routine != *routine)
    }
    TraceEvent::RoutineRejected { .. }
    | TraceEvent::RoutineSkipped { .. }
    | TraceEvent::RoutineResumed { .. } => {}
    // sent to clients for the work they happened during, but not logged: a repeating timer would crowd the log
    TraceEvent::TimerCreated { .. }
    | TraceEvent::TimerCancelled { .. }
    | TraceEvent::TimerPaused { .. }
    | TraceEvent::TimerResumed { .. }
    | TraceEvent::TimerFired { .. }
    | TraceEvent::TimerCompleted { .. }
    | TraceEvent::TimerAbandoned { .. } => return,
    // handled by `ingest`, never logged
    TraceEvent::LedsRGBChange { .. }
    | TraceEvent::ConfigsInUse { .. }
    | TraceEvent::ConfigChange { .. } => return,
  }

  if snapshot.log.len() >= LOG_CAPACITY {
    snapshot.log.pop_front();
  }
  snapshot.log.push_back(record.clone());
}

/// The running system with this id. Despawned systems are kept for a while, but nothing more happens to them.
fn running(systems: &mut [System], id: u64) -> Option<&mut System> {
  systems
    .iter_mut()
    .find(|s| s.id == id && s.despawned_ms.is_none())
}

fn push_history(system: &mut System, entry: HistoryEntry) {
  if system.history.len() >= HISTORY_PER_SYSTEM {
    system.history.pop_front();
  }
  system.history.push_back(entry);
}

/// Ends the routine steps the system still holds, as when it's despawned mid-step
fn end_open_steps(system: &mut System, at_ms: u64, how: StepEnding) {
  for entry in system.history.iter_mut() {
    if let HistoryEntry::RoutineStep {
      ended_ms: ended_ms @ None,
      ending,
      ..
    } = entry
    {
      *ended_ms = Some(at_ms);
      *ending = Some(how);
    }
  }
}

/// Drops the log, despawned systems, and each running system's history and recent events, as of `at_ms`. A system
/// keeps its latest status, and the routine steps it still holds, so what's current still shows.
fn clear_history(snapshot: &mut Snapshot, at_ms: u64) {
  snapshot.log.clear();
  snapshot.work.clear();
  snapshot
    .systems
    .retain(|system| system.despawned_ms.is_none());
  for system in &mut snapshot.systems {
    let held = system
      .history
      .drain(..)
      .filter(|entry| matches!(entry, HistoryEntry::RoutineStep { ended_ms: None, .. }));
    system.history = std::iter::once(HistoryEntry::HistoryCleared {
      at_ms,
      active: system.active,
    })
    .chain(held)
    .collect();
    system.recent_events.clear();
    let latest = system.recent_statuses.pop_back();
    system.recent_statuses = latest.into_iter().collect();
  }
}

/// Drops the earliest despawned systems beyond the number kept
fn forget_old_despawned(systems: &mut Vec<System>) {
  // by when, then by place in the list, as several are often despawned in the same millisecond
  let mut despawned: Vec<(u64, usize)> = systems
    .iter()
    .enumerate()
    .filter_map(|(index, s)| s.despawned_ms.map(|at| (at, index)))
    .collect();
  if despawned.len() <= DESPAWNED_KEPT {
    return;
  }
  despawned.sort_unstable();
  let dropped: HashSet<usize> = despawned[..despawned.len() - DESPAWNED_KEPT]
    .iter()
    .map(|(_, index)| *index)
    .collect();
  let mut index = 0;
  systems.retain(|_| {
    index += 1;
    !dropped.contains(&(index - 1))
  });
}

fn serialize(message: &ServerMessage) -> Option<Utf8Bytes> {
  match serde_json::to_string(message) {
    Ok(json) => Some(json.into()),
    Err(err) => {
      log::error!(target: "frontbox::console", "Unable to serialize console message: {err}");
      None
    }
  }
}

/// The console's state as exported, with when
#[derive(serde::Serialize)]
struct Export {
  /// The wall-clock time, in UTC
  exported_at: String,
  /// The console's time then, in milliseconds since it started, to compare with the `at_ms` times in it
  console_ms: u64,
  snapshot: Snapshot,
  /// The latest records of work the run loop handled, oldest first, which aren't in the snapshot's log
  handled_work: VecDeque<HandledWork>,
}

/// What a client gets when it first connects
pub(crate) struct Subscription {
  pub init: Utf8Bytes,
  pub events: broadcast::Receiver<Utf8Bytes>,
  pub leds: broadcast::Receiver<Utf8Bytes>,
  pub displays: broadcast::Receiver<Bytes>,
}

struct HubState {
  snapshot: Snapshot,
  started: Instant,
  next_seq: u64,
  /// The latest records of work the run loop handled, oldest first (`ConsoleHub::record_work`), including every tick
  handled_work: VecDeque<HandledWork>,
  /// Which systems do what on ticks, from every tick's record, the traces sent during it, and the work it caused
  tick_loop: TickLoop,
  /// The root of recent work, by id (`WorkRecord::root`), and the order they were added in, to forget the oldest
  work_roots: HashMap<u64, u64>,
  work_roots_order: VecDeque<u64>,
  light_radius: f32,
  resources: Arc<Resources>,
  /// Image files for `snapshot.planes`, by the same index
  plane_images: Vec<Option<PathBuf>>,
  /// Where requests from clients (e.g. pressing a switch) go into the app. `None` until `AppTracer::init`.
  control: Option<mpsc::UnboundedSender<TracerControlEvent>>,
  /// The app's metrics database, for history. `None` until `AppTracer::init`, or when the app has none.
  metrics: Option<MetricsDb>,
  led_names: LedNames,
  /// LED colors changed since the last `flush_leds`
  pending_leds: BTreeMap<String, Rgb>,
  /// For `snapshot.displays`, by the same index
  display_frames: Vec<DisplayFrame>,
  /// What the scene editor last asked the machine to show, until `EditorPreviewSystem` takes it
  machine_preview: Option<MachinePreview>,
  /// The last scene shown on the machine, by how it's written to a file, so one that hasn't changed isn't loaded again
  machine_scene: Option<(String, Arc<Scene>)>,
  /// Where macros are asked to play, and told what the app does. `None` until the console starts.
  player: Option<mpsc::UnboundedSender<PlayerInput>>,
}

impl HubState {
  fn remember_root(&mut self, work: u64, root: u64) {
    if self.work_roots_order.len() >= WORK_ROOTS_KEPT
      && let Some(oldest) = self.work_roots_order.pop_front()
    {
      self.work_roots.remove(&oldest);
    }
    self.work_roots_order.push_back(work);
    self.work_roots.insert(work, root);
  }

  /// Clears the snapshot's history (see `clear_history`) and every record of work the run loop handled, as of `at_ms`
  fn clear_history(&mut self, at_ms: u64) {
    clear_history(&mut self.snapshot, at_ms);
    self.handled_work.clear();
    self.tick_loop.clear_history(at_ms);
    self.snapshot.tick_loop = self.tick_loop.view();
  }
}

/// (expansion board address, breakout, index) to LED name
type LedNames = HashMap<(u8, Option<u8>, u8), String>;

/// A display's newest frame, as the message that sends it
struct DisplayFrame {
  latest: Option<Bytes>,
  /// Whether `latest` hasn't been sent yet
  pending: bool,
}

/// The app's control event for setting a switch from the console
fn switch_control(switch_id: usize, closed: bool) -> TracerControlEvent {
  if closed {
    TracerControlEvent::CloseSwitch { switch_id }
  } else {
    TracerControlEvent::OpenSwitch { switch_id }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use frontbox_core::prelude::app_tracer::{ActivityCause, DespawnCause};
  use frontbox_core::prelude::{Config, Ranges};

  fn turns(value: i64) -> ConfigView {
    let config = Config::new("Turns", "", 3u8, Ranges::u8(1, 5));
    ConfigView::new(config.display(), ConfigDomainValue::Int(value))
  }

  #[test]
  fn config_traces_update_the_snapshot_without_logging() {
    let hub = ConsoleHub::new();
    hub.ingest(TraceEvent::ConfigsInUse {
      configs: vec![turns(3)],
    });
    hub.ingest(TraceEvent::ConfigChange { config: turns(4) });

    let state = hub.state.lock().unwrap();
    assert_eq!(
      state.snapshot.configs["Turns"].value,
      ConfigDomainValue::Int(4)
    );
    assert!(state.snapshot.log.is_empty());
  }

  #[test]
  fn a_trace_keeps_the_work_and_system_it_came_from() {
    let hub = ConsoleHub::new();
    hub.ingest(Trace {
      work: Some(7),
      system: Some(3),
      loop_us: 1200,
      event: spawned(3, None),
    });

    let state = hub.state.lock().unwrap();
    let record = state.snapshot.log.back().unwrap();
    assert_eq!(
      (record.work, record.system, record.loop_us),
      (Some(7), Some(3), 1200)
    );
  }

  /// The record of work `id`, labelled `label`, caused by `cause`
  fn work(id: u64, label: &'static str, cause: Option<u64>) -> HandledWork {
    HandledWork {
      id,
      cause,
      by: None,
      scheduled_by: None,
      label,
      type_name: None,
      loop_us: 0,
      duration_us: 0,
      queue_depth: 0,
      skipped: Vec::new(),
    }
  }

  /// The ids of the work sent to clients, oldest first
  fn sent_work(hub: &ConsoleHub) -> Vec<u64> {
    let state = hub.state.lock().unwrap();
    state.snapshot.work.iter().map(|record| record.id).collect()
  }

  /// A tick, `id`, starting `at_ms` into the run loop
  fn tick(hub: &ConsoleHub, id: u64, at_ms: u64) {
    hub.record_work(HandledWork {
      loop_us: at_ms * 1000,
      duration_us: 200,
      ..work(id, "Tick", None)
    });
  }

  /// LEDs the system `system` set during the work `work`
  fn leds_set(hub: &ConsoleHub, work: u64, system: u64) {
    hub.ingest(Trace {
      work: Some(work),
      system: Some(system),
      loop_us: 0,
      event: TraceEvent::LedsRGBChange {
        expansion: 0,
        breakout: None,
        states: Vec::new(),
      },
    });
  }

  /// The types of the messages sent to clients since the last call
  fn sent(subscription: &mut Subscription) -> Vec<String> {
    let mut types = Vec::new();
    while let Ok(message) = subscription.events.try_recv() {
      let value: serde_json::Value = serde_json::from_str(message.as_str()).unwrap();
      types.push(value["type"].as_str().unwrap().to_string());
    }
    types
  }

  /// The members of the tick loop, as "system: effect"
  fn members(hub: &ConsoleHub) -> Vec<String> {
    let state = hub.state.lock().unwrap();
    state
      .snapshot
      .tick_loop
      .members
      .iter()
      .map(|member| format!("{:?}: {}", member.system, member.effect))
      .collect()
  }

  #[test]
  fn handled_work_is_kept_apart_from_the_log_and_bounded() {
    let hub = ConsoleHub::new();
    for id in 0..HANDLED_WORK_CAPACITY as u64 + 5 {
      hub.record_work(work(id, "Tick", None));
    }

    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.log.is_empty());
    assert_eq!(state.handled_work.len(), HANDLED_WORK_CAPACITY);
    assert_eq!(
      state.handled_work.front().unwrap().id,
      5,
      "the oldest go first"
    );
  }

  #[test]
  fn work_other_than_a_tick_is_sent_as_it_arrives() {
    let hub = ConsoleHub::new();
    hub.record_work(work(1, "SwitchStateChange", None));
    hub.record_work(work(2, "EmitEvent", Some(1)));

    assert_eq!(sent_work(&hub), [1, 2]);
  }

  #[test]
  fn steady_ticks_send_nothing_but_their_stats() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    for id in 1..=100 {
      tick(&hub, id, id * 33);
      // queued by the system, so it arrives after the tick's record
      leds_set(&hub, id, 7);
    }
    assert_eq!(
      sent(&mut subscription),
      ["TickLoop"],
      "the member joining, once"
    );
    assert_eq!(members(&hub), ["Some(7): set LEDs"]);
    assert!(sent_work(&hub).is_empty(), "ticks aren't sent as work");

    hub.flush_tick_stats();
    hub.flush_tick_stats();
    assert_eq!(
      sent(&mut subscription),
      ["TickStats"],
      "and only once the loop has ticked again"
    );
  }

  #[test]
  fn a_member_done_every_so_often_stays_a_member() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    // 20 seconds of ticks, with the status reported about once a second
    for id in 1..=600 {
      if id % 30 == 0 {
        hub.ingest(Trace {
          work: Some(id),
          system: Some(4),
          loop_us: 0,
          event: TraceEvent::SystemStatusReported {
            id: 4,
            status: serde_json::json!({}),
          },
        });
      }
      tick(&hub, id, id * 33);
    }
    // the statuses themselves are sent as traces, for the Systems tab
    let sent: Vec<String> = sent(&mut subscription)
      .into_iter()
      .filter(|kind| kind != "Trace")
      .collect();
    assert_eq!(sent, ["TickLoop"]);
    assert_eq!(members(&hub), ["Some(4): reported its status"]);
  }

  #[test]
  fn a_member_joining_and_leaving_are_one_change_each() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    for id in 1..=100 {
      tick(&hub, id, id * 33);
      leds_set(&hub, id, 7);
    }
    sent(&mut subscription);

    // another system joins for a while, then stops
    for id in 101..=400 {
      tick(&hub, id, id * 33);
      leds_set(&hub, id, 7);
      if id <= 200 {
        leds_set(&hub, id, 9);
      }
    }
    assert_eq!(
      sent(&mut subscription),
      ["TickLoop", "TickLoop"],
      "one to join, one to leave"
    );
    assert_eq!(members(&hub), ["Some(7): set LEDs"]);

    let state = hub.state.lock().unwrap();
    let history = &state.snapshot.tick_loop.history;
    assert!(
      matches!(&history[0], TickLoopEntry::Changed { joined, left, .. } if joined.is_empty() && left.len() == 1),
      "the latest change, newest first"
    );
  }

  #[test]
  fn a_member_done_at_uneven_gaps_leaves_and_comes_back_once_at_most() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    // ticks every 33 ms for two minutes; the status is reported in bursts a second apart, then 13 s go by, again and
    // again, as a system re-checking something now and then does
    let mut reported = Vec::new();
    let mut at = 0;
    for _ in 0..8 {
      for _ in 0..3 {
        reported.push(at);
        at += 1_000;
      }
      at += 13_000;
    }
    for id in 1..=(at / 33) {
      let ms = id * 33;
      if reported.iter().any(|report| (ms..ms + 33).contains(report)) {
        hub.ingest(Trace {
          work: Some(id),
          system: Some(4),
          loop_us: 0,
          event: TraceEvent::SystemStatusReported {
            id: 4,
            status: serde_json::json!({}),
          },
        });
      }
      tick(&hub, id, ms);
    }
    let changes = sent(&mut subscription)
      .into_iter()
      .filter(|kind| kind == "TickLoop")
      .count();
    assert!(
      changes <= 3,
      "joins, may leave once after the first long gap and come back, then stays: {changes} changes"
    );
    assert_eq!(members(&hub), ["Some(4): reported its status"]);
  }

  #[test]
  fn a_state_re_set_to_its_value_comes_and_goes_without_changing_the_shape() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    let re_set = |hub: &ConsoleHub, id: u64| {
      hub.record_work(HandledWork {
        type_name: Some("game::Phase"),
        ..work(id, "SetState", Some(id - 1))
      })
    };
    // a state re-set on every tick for a while, then not
    for id in (1..=400).step_by(2) {
      tick(&hub, id, id * 33);
      if id < 200 {
        re_set(&hub, id + 1);
      }
    }
    let changes = sent(&mut subscription);
    assert!(
      !changes.iter().any(|kind| kind == "TickLoop"),
      "no change to the shape"
    );
    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.tick_loop.history.is_empty());
    drop(state);

    // still listed, with its rate, while it's done
    let hub = ConsoleHub::new();
    for id in (1..=100).step_by(2) {
      tick(&hub, id, id * 33);
      re_set(&hub, id + 1);
    }
    hub.flush_tick_stats();
    let state = hub.state.lock().unwrap();
    let members = &state.snapshot.tick_loop.members;
    assert_eq!(members.len(), 1);
    assert!(members[0].no_effect && members[0].per_second > 0.0);
  }

  #[test]
  fn work_a_tick_caused_is_sent_when_it_changed_something() {
    let hub = ConsoleHub::new();
    tick(&hub, 1, 33);
    // a state set to the value it had
    hub.record_work(HandledWork {
      type_name: Some("game::Phase"),
      ..work(2, "SetState", Some(1))
    });
    // a state set to a new value
    hub.ingest(Trace {
      work: Some(3),
      system: None,
      loop_us: 0,
      event: TraceEvent::StateChange {
        name: "game::Phase",
        value: Some(serde_json::json!("Playing")),
      },
    });
    hub.record_work(HandledWork {
      type_name: Some("game::Phase"),
      ..work(3, "SetState", Some(1))
    });
    hub.record_work(work(4, "EmitEvent", Some(1)));

    assert_eq!(sent_work(&hub), [3, 4]);
    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.work.iter().all(|record| record.on_tick));
    drop(state);
    assert!(members(&hub).contains(&"None: re-set Phase, unchanged".to_string()));
  }

  #[test]
  fn a_records_root_is_its_causes_root_or_itself() {
    let hub = ConsoleHub::new();
    hub.record_work(work(1, "SwitchStateChange", None));
    hub.record_work(work(2, "EmitEvent", Some(1)));
    hub.record_work(work(3, "EmitEvent", Some(2)));
    tick(&hub, 10, 33);
    hub.record_work(work(11, "EmitEvent", Some(10)));
    hub.record_work(work(12, "EmitEvent", Some(11)));
    // a cause that isn't known
    hub.record_work(work(13, "EmitEvent", Some(99)));

    let state = hub.state.lock().unwrap();
    let roots: Vec<(u64, u64)> = state
      .snapshot
      .work
      .iter()
      .map(|record| (record.id, record.root))
      .collect();
    assert_eq!(
      roots,
      [(1, 1), (2, 1), (3, 1), (11, 11), (12, 11), (13, 13)]
    );
  }

  #[test]
  fn ticks_are_summed_up_in_spans_sent_with_the_stats_and_cleared_with_the_history() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    // ticks over a quarter of a second: spans from 0 ms and 100 ms close, and the one from 200 ms is still open
    for id in 1..=8 {
      hub.record_work(HandledWork {
        loop_us: id * 33_000,
        duration_us: id * 10,
        queue_depth: id as usize,
        ..work(id, "Tick", None)
      });
    }
    sent(&mut subscription);
    hub.flush_tick_stats();

    let message = subscription.events.try_recv().unwrap();
    let stats: serde_json::Value = serde_json::from_str(message.as_str()).unwrap();
    let buckets = stats["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 2);
    assert_eq!(buckets[0]["from_us"], 0);
    assert_eq!(buckets[0]["ticks"], 3, "at 33, 66, and 99 ms");
    assert_eq!(buckets[1]["from_us"], 100_000);
    assert_eq!(buckets[1]["duration_max_us"], 60);
    assert_eq!(buckets[1]["queue_depth_max"], 6);
    assert_eq!(hub.state.lock().unwrap().snapshot.tick_loop.series.len(), 2);

    hub.clear_history();
    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.tick_loop.series.is_empty());
  }

  #[test]
  fn clearing_the_history_keeps_the_tick_loops_members() {
    let hub = ConsoleHub::new();
    for id in 1..=100 {
      tick(&hub, id, id * 33);
      leds_set(&hub, id, 7);
    }
    hub.clear_history();

    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.tick_loop.history.is_empty());
    assert_eq!(state.snapshot.tick_loop.members.len(), 1);
  }

  #[test]
  fn clearing_the_history_clears_the_work() {
    let hub = ConsoleHub::new();
    hub.record_work(work(1, "Tick", None));
    hub.record_work(work(2, "EmitEvent", None));

    hub.clear_history();
    // what the cleared tick caused no longer brings it back
    hub.record_work(work(3, "EmitEvent", Some(1)));

    assert_eq!(sent_work(&hub), [3]);
    let state = hub.state.lock().unwrap();
    assert_eq!(state.handled_work.len(), 1);
  }

  #[test]
  fn a_game_starting_clears_the_work_when_asked() {
    let hub = ConsoleHub::new();
    hub.record_work(work(1, "EmitEvent", None));
    hub.ingest(TraceEvent::Event {
      type_name: type_name::<RoutineStarted<GameStarting>>(),
      event: None,
      sender: None,
    });

    assert!(sent_work(&hub).is_empty());
    assert!(hub.state.lock().unwrap().handled_work.is_empty());
  }

  #[test]
  fn timer_traces_are_sent_but_not_logged_and_firings_are_left_to_their_work() {
    let hub = ConsoleHub::new();
    let mut subscription = hub.subscribe().unwrap();
    hub.ingest(TraceEvent::TimerCreated {
      system: 1,
      timer: 2,
      signals: vec!["Pulse"],
      interval_ms: 100,
      fires: None,
    });
    hub.ingest(TraceEvent::TimerFired {
      system: 1,
      timer: 2,
      signal: "Pulse",
    });

    let mut sent = Vec::new();
    while let Ok(message) = subscription.events.try_recv() {
      sent.push(message.to_string());
    }
    assert_eq!(sent.len(), 1, "only the creation is sent: {sent:?}");
    assert!(sent[0].contains("TimerCreated"));
    assert!(hub.state.lock().unwrap().snapshot.log.is_empty());
  }

  #[test]
  fn state_traces_update_the_states_without_logging() {
    let hub = ConsoleHub::new();
    let set = |value| TraceEvent::StateChange {
      name: "Phase",
      value,
    };

    hub.ingest(set(Some("Active".into())));
    {
      let state = hub.state.lock().unwrap();
      assert_eq!(state.snapshot.states["Phase"], "Active");
      assert!(state.snapshot.log.is_empty());
    }

    hub.ingest(set(None));
    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.states.is_empty());
  }

  fn spawned(id: u64, parent: Option<u64>) -> TraceEvent {
    TraceEvent::SystemSpawned {
      id,
      name: "player1",
      parent,
      active: true,
      group: true,
      public: false,
      description: None,
    }
  }

  /// The history of the system with this id
  fn history(hub: &ConsoleHub, id: u64) -> Vec<HistoryEntry> {
    let state = hub.state.lock().unwrap();
    let system = state.snapshot.systems.iter().find(|s| s.id == id).unwrap();
    system.history.iter().cloned().collect()
  }

  #[test]
  fn systems_are_listed_with_their_parents_and_kept_once_despawned() {
    let hub = ConsoleHub::new();

    hub.ingest(spawned(1, None));
    hub.ingest(spawned(2, Some(1)));
    {
      let state = hub.state.lock().unwrap();
      let parents: Vec<_> = state
        .snapshot
        .systems
        .iter()
        .map(|s| (s.id, s.parent))
        .collect();
      assert_eq!(parents, [(1, None), (2, Some(1))]);
    }

    hub.ingest(TraceEvent::SystemDespawned {
      id: 2,
      cause: DespawnCause::Itself,
    });
    let state = hub.state.lock().unwrap();
    let despawned: Vec<_> = state
      .snapshot
      .systems
      .iter()
      .map(|s| (s.id, s.despawned_ms.is_some()))
      .collect();
    assert_eq!(despawned, [(1, false), (2, true)]);
  }

  #[test]
  fn a_system_keeps_what_was_found_for_its_dependencies() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));
    let dependencies = vec![
      frontbox_core::prelude::CheckedDependency {
        name: "CoinDoorSystem",
        found: Some(2),
      },
      frontbox_core::prelude::CheckedDependency {
        name: "SoundSystem",
        found: None,
      },
    ];
    hub.ingest(TraceEvent::SystemDependenciesChecked {
      id: 1,
      dependencies: dependencies.clone(),
    });

    let state = hub.state.lock().unwrap();
    assert_eq!(state.snapshot.systems[0].dependencies, dependencies);
  }

  #[test]
  fn only_the_latest_despawned_systems_are_kept() {
    let hub = ConsoleHub::new();
    for id in 0..(DESPAWNED_KEPT as u64 + 5) {
      hub.ingest(spawned(id, None));
      hub.ingest(TraceEvent::SystemDespawned {
        id,
        cause: DespawnCause::Itself,
      });
    }

    let state = hub.state.lock().unwrap();
    assert_eq!(state.snapshot.systems.len(), DESPAWNED_KEPT);
    assert!(
      state
        .snapshot
        .systems
        .iter()
        .any(|s| s.id == DESPAWNED_KEPT as u64 + 4),
      "the latest is kept"
    );
    assert!(
      !state.snapshot.systems.iter().any(|s| s.id == 0),
      "the earliest is dropped"
    );
  }

  #[test]
  fn a_systems_history_records_its_activity_with_causes() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));
    hub.ingest(spawned(2, Some(1)));
    let cause = ActivityCause::Parent { id: 1 };

    hub.ingest(TraceEvent::SystemActiveStateChange {
      id: 2,
      active: false,
      cause,
    });

    let entries = history(&hub, 2);
    assert!(matches!(
      entries[0],
      HistoryEntry::Spawned { active: true, .. }
    ));
    assert!(
      matches!(entries[1], HistoryEntry::ActivityChanged { active: false, cause: c, .. } if c == cause)
    );
  }

  #[test]
  fn a_routine_step_runs_until_it_ends() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));

    hub.ingest(TraceEvent::RoutineStep {
      routine: "TurnEnding",
      participant: 1,
    });
    assert!(matches!(
      history(&hub, 1)[1],
      HistoryEntry::RoutineStep {
        ended_ms: None,
        ending: None,
        ..
      }
    ));

    hub.ingest(TraceEvent::RoutineStepEnded {
      routine: "TurnEnding",
      participant: 1,
      ending: StepEnding::Halted,
    });
    assert!(matches!(
      history(&hub, 1)[1],
      HistoryEntry::RoutineStep {
        ended_ms: Some(_),
        ending: Some(StepEnding::Halted),
        ..
      }
    ));
  }

  #[test]
  fn a_despawn_mid_step_ends_the_step() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));
    hub.ingest(TraceEvent::RoutineStep {
      routine: "TurnEnding",
      participant: 1,
    });

    hub.ingest(TraceEvent::SystemDespawned {
      id: 1,
      cause: DespawnCause::Itself,
    });

    let entries = history(&hub, 1);
    assert!(matches!(
      entries[1],
      HistoryEntry::RoutineStep {
        ending: Some(StepEnding::Stopped),
        ..
      }
    ));
    assert!(matches!(
      entries[2],
      HistoryEntry::Despawned {
        cause: DespawnCause::Itself,
        ..
      }
    ));
  }

  #[test]
  fn events_a_system_emits_are_in_its_history() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));

    hub.ingest(TraceEvent::Event {
      type_name: "BallSaved",
      event: None,
      sender: Some(1),
    });

    assert!(matches!(
      history(&hub, 1)[1],
      HistoryEntry::Emitted {
        event: "BallSaved",
        ..
      }
    ));
  }

  #[test]
  fn statuses_a_system_reports_are_in_its_history_and_the_latest_is_kept() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));

    for pokes in 1..=RECENT_STATUSES_PER_SYSTEM + 2 {
      hub.ingest(TraceEvent::SystemStatusReported {
        id: 1,
        status: serde_json::json!({ "pokes": pokes }),
      });
    }

    assert!(matches!(
      history(&hub, 1)[1],
      HistoryEntry::StatusReported { .. }
    ));
    let state = hub.state.lock().unwrap();
    let system = &state.snapshot.systems[0];
    assert_eq!(system.recent_statuses.len(), RECENT_STATUSES_PER_SYSTEM);
    assert!(matches!(
      &system.recent_statuses.back().unwrap().event,
      TraceEvent::SystemStatusReported { status, .. } if *status == serde_json::json!({ "pokes": RECENT_STATUSES_PER_SYSTEM + 2 })
    ));
  }

  #[test]
  fn clearing_the_history_keeps_only_what_is_current() {
    let hub = ConsoleHub::new();
    hub.ingest(spawned(1, None));
    hub.ingest(spawned(2, None));
    hub.ingest(TraceEvent::SystemDespawned {
      id: 2,
      cause: DespawnCause::Itself,
    });
    for pokes in 0..2 {
      hub.ingest(TraceEvent::SystemStatusReported {
        id: 1,
        status: serde_json::json!({ "pokes": pokes }),
      });
    }
    hub.ingest(TraceEvent::RoutineStep {
      routine: "TurnEnding",
      participant: 1,
    });
    hub.ingest(TraceEvent::RoutineStep {
      routine: "BallDraining",
      participant: 1,
    });
    hub.ingest(TraceEvent::RoutineStepEnded {
      routine: "BallDraining",
      participant: 1,
      ending: StepEnding::Completed,
    });

    hub.clear_history();

    let entries = history(&hub, 1);
    assert!(matches!(
      entries[..],
      [
        HistoryEntry::HistoryCleared { active: true, .. },
        HistoryEntry::RoutineStep {
          routine: "TurnEnding",
          ended_ms: None,
          ..
        }
      ]
    ));
    let state = hub.state.lock().unwrap();
    assert!(state.snapshot.log.is_empty());
    assert_eq!(
      state.snapshot.systems.len(),
      1,
      "the despawned system is gone"
    );
    let statuses = &state.snapshot.systems[0].recent_statuses;
    assert_eq!(statuses.len(), 1);
    assert!(matches!(
      &statuses[0].event,
      TraceEvent::SystemStatusReported { status, .. } if *status == serde_json::json!({ "pokes": 1 })
    ));
  }

  #[test]
  fn only_known_configs_are_sent_to_the_app() {
    let hub = ConsoleHub::new();
    let (control, mut app) = mpsc::unbounded_channel();
    hub.set_control(control);
    hub.ingest(TraceEvent::ConfigsInUse {
      configs: vec![turns(3)],
    });

    hub.set_config("Balls".into(), ConfigDomainValue::Int(4));
    hub.set_config("Turns".into(), ConfigDomainValue::Int(4));

    let Ok(TracerControlEvent::SetConfig { key, value }) = app.try_recv() else {
      panic!("expected the known config to be sent");
    };
    assert_eq!((key.as_str(), value), ("Turns", ConfigDomainValue::Int(4)));
    assert!(app.try_recv().is_err());
  }

  fn display(name: &str) -> DisplayView {
    DisplayView {
      name: name.into(),
      width: 2,
      height: 1,
      placement: None,
    }
  }

  #[test]
  fn only_the_newest_frame_of_a_display_is_sent_and_only_once() {
    let hub = ConsoleHub::new();
    hub.add_display(display("Dmd"));
    let other = hub.add_display(display("Lcd"));
    let mut frames = hub.subscribe().unwrap().displays;

    hub.set_display_frame(other, &[image::Rgb([1, 2, 3]), image::Rgb([4, 5, 6])]);
    hub.set_display_frame(other, &[image::Rgb([7, 8, 9]), image::Rgb([10, 11, 12])]);
    hub.flush_displays();
    hub.flush_displays();

    let newest = [BINARY_DISPLAY_FRAME, 1, 7, 8, 9, 10, 11, 12];
    assert_eq!(frames.try_recv().unwrap()[..], newest);
    assert!(frames.try_recv().is_err());
    assert_eq!(
      hub
        .display_frames()
        .iter()
        .map(|frame| &frame[..])
        .collect::<Vec<_>>(),
      [&newest[..]]
    );
  }
}
