use frontbox_core::prelude::{AppConfig, Hardware, app_tracer::*};
use frontbox_metrics::MetricsDb;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::sync::mpsc;

use crate::console_hub::ConsoleHub;
use crate::macro_player::MacroPlayer;
use crate::server;
use crate::{ConsoleDisplay, EditorPreviewSystem};

pub const DEFAULT_ADDR: ([u8; 4], u16) = ([0, 0, 0, 0], 3000);

const LED_FLUSH_INTERVAL: Duration = Duration::from_millis(50);
/// About 30 frames a second, which is plenty to watch a display by
const DISPLAY_FLUSH_INTERVAL: Duration = Duration::from_millis(33);
/// How often the tick loop's rates and durations are sent
const TICK_STATS_INTERVAL: Duration = Duration::from_secs(1);

/// Web-based dashboard for visualizing Frontbox state.
///
/// ```rust,ignore
/// app.tracer(
///   WebTracer::new()
///     .port(3100)
/// );
/// ```
///
/// Nothing starts until the app boots, so a `WebTracer` can be built outside of a tokio runtime.
pub struct WebTracer {
  tx: mpsc::UnboundedSender<TracerMessage>,
  /// Taken when the console starts in `init`; events sent before then wait in the channel
  rx: Option<mpsc::UnboundedReceiver<TracerMessage>>,
  hub: ConsoleHub,
  addr: SocketAddr,
}

impl WebTracer {
  pub fn new() -> Self {
    let (tx, rx) = mpsc::unbounded_channel::<TracerMessage>();
    Self {
      tx,
      rx: Some(rx),
      hub: ConsoleHub::new(),
      addr: DEFAULT_ADDR.into(),
    }
  }

  /// Address to serve the console on. Defaults to `0.0.0.0:3000`.
  pub fn addr(mut self, addr: impl Into<SocketAddr>) -> Self {
    self.addr = addr.into();
    self
  }

  /// Port to serve the console on, keeping the address
  pub fn port(mut self, port: u16) -> Self {
    self.addr.set_port(port);
    self
  }

  /// Shows a display in the console, when added to it as a mirror
  ///
  /// ```rust,ignore
  /// let console = WebTracer::new();
  /// app.system(DisplaySystem::new().display(
  ///   DisplayDefinition::new("Dmd", Pin2Dmd::new(128, 32, PanelType::Rgb))
  ///     .mirror(console.display_view().on(&planes::BACKBOX, Vec2::new(4.0, 2.0), Vec2::new(12.0, 3.0))),
  /// ));
  /// app.tracer(console);
  /// ```
  pub fn display_view(&self) -> ConsoleDisplay {
    ConsoleDisplay::new(self.hub.clone())
  }

  /// Shows the scene open in the console's scene editor on the machine itself, when added to the app. See
  /// [`EditorPreviewSystem`].
  ///
  /// ```rust,ignore
  /// let console = WebTracer::new();
  /// app.system(console.editor_preview());
  /// app.tracer(console);
  /// ```
  pub fn editor_preview(&self) -> EditorPreviewSystem {
    EditorPreviewSystem::new(self.hub.clone())
  }

  fn start(&mut self) {
    let Some(mut rx) = self.rx.take() else {
      return;
    };
    // ConsoleHub is a cheap handle to shared state; each task gets its own clone
    let recv_hub = self.hub.clone();
    tokio::spawn(async move {
      while let Some(message) = rx.recv().await {
        match message {
          TracerMessage::Trace(trace) => recv_hub.ingest(trace),
          TracerMessage::WorkHandled(work) => recv_hub.record_work(work),
        }
      }
      log::info!(target: "frontbox::console", "Trace event channel closed");
    });
    tokio::spawn(server::serve(self.hub.clone(), self.addr));

    let (player, inputs) = mpsc::unbounded_channel();
    self.hub.set_macro_player(player);
    tokio::spawn(MacroPlayer::new(self.hub.clone(), inputs).run());

    // LED colors go out together at a steady rate rather than as each batch arrives
    let led_hub = self.hub.clone();
    tokio::spawn(async move {
      let mut interval = tokio::time::interval(LED_FLUSH_INTERVAL);
      interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
      loop {
        interval.tick().await;
        led_hub.flush_leds();
      }
    });

    // the tick loop's rates and durations, which change every tick, at a steady rate
    let tick_hub = self.hub.clone();
    tokio::spawn(async move {
      let mut interval = tokio::time::interval(TICK_STATS_INTERVAL);
      interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
      loop {
        interval.tick().await;
        tick_hub.flush_tick_stats();
      }
    });

    // and display frames, so a display changing every tick doesn't send every frame
    let display_hub = self.hub.clone();
    tokio::spawn(async move {
      let mut interval = tokio::time::interval(DISPLAY_FLUSH_INTERVAL);
      interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
      loop {
        interval.tick().await;
        display_hub.flush_displays();
      }
    });
  }
}

impl Default for WebTracer {
  fn default() -> Self {
    Self::new()
  }
}

impl AppTracer for WebTracer {
  fn init(
    &mut self,
    hardware: &Hardware,
    config: &AppConfig,
    control: mpsc::UnboundedSender<TracerControlEvent>,
    metrics: Option<MetricsDb>,
  ) {
    // the app calls this at boot, inside its runtime
    self.hub.set_control(control);
    self.hub.set_metrics(metrics);
    self.hub.set_light_radius(config.light_radius);
    self.hub.set_resources(config.resources.clone());
    self.hub.set_planes(&config.planes);
    self.start();
    self.hub.set_hardware(hardware.clone());
  }

  fn sender(&self) -> mpsc::UnboundedSender<TracerMessage> {
    self.tx.clone()
  }
}
