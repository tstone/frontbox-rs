use crate::app::app_tracer::AppTracer;
use crate::app::emergency_stop::EmergencyStop;
use crate::app::run_loop;
use crate::machine::*;
use crate::metrics::MetricsDb;
use crate::operator_config::ConfigCollection;
use crate::prelude::app_message::AppMessage;
use crate::prelude::app_tracer::TracerControlEvent;
use crate::prelude::*;
use crate::provided::{DependencyCheckSystem, PowerFilterSystem, WatchdogSystem};
use crate::systems::routine::Routines;
use futures_util::FutureExt;
use std::any::{TypeId, type_name};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

/// Main runnable of Frontbox
pub struct App {
  systems: Vec<SystemContainer>,
  tracers: Vec<Box<dyn AppTracer>>,
  configs: ConfigCollection,
  boot_config: BootConfig,
  routines: HashMap<TypeId, RoutineDefinition>,
  planes: Vec<AppPlane>,
  resources: Resources,
  os_shutdown: Box<dyn FnOnce() + Send>,
}

impl App {
  pub fn new(boot_config: BootConfig) -> Self {
    let configs = match boot_config.config_path.clone() {
      Some(path) => ConfigCollection::load_from_disk(path),
      None => ConfigCollection::default(),
    };

    Self {
      systems: Vec::new(),
      tracers: Vec::new(),
      configs,
      resources: Resources::in_folder(boot_config.content_path.clone()),
      boot_config,
      routines: HashMap::new(),
      planes: Vec::new(),
      os_shutdown: Box::new(shut_down_os),
    }
  }

  /// Register and launch system at startup
  pub fn system(&mut self, system: impl Into<SystemContainer>) -> &mut Self {
    self.systems.push(system.into());
    self
  }

  /// Define the routine for `E`: the systems, in order, that take part when one is started. See [routines](crate::systems::routine)
  pub fn routine<E: Event>(&mut self, definition: RoutineDefinition) -> &mut Self {
    if self
      .routines
      .insert(TypeId::of::<E>(), definition)
      .is_some()
    {
      log::warn!(
        target: "frontbox::app",
        "Routine {} was defined twice; the last definition wins",
        type_name::<E>()
      );
    }
    self
  }

  /// Add a surface of the machine, which scene files can then name and tracers are told about. Pass the plane, or
  /// `app_plane!(planes::PLAYFIELD)` so positions on it can be copied as code.
  pub fn plane(&mut self, plane: impl Into<AppPlane>) -> &mut Self {
    self.planes.push(plane.into());
    self
  }

  /// What the app is made with that isn't a system: what's in its content folder, and what code adds here, such as the
  /// fonts and scenes a crate comes with. It can be used right away, so a scene opened while the app is built finds
  /// what was added before it. Systems reach it as `ctx.resources`, where nothing more can be added.
  ///
  /// ```rust
  /// # use frontbox_core::prelude::*;
  /// # struct Greetings;
  /// # impl Resource for Greetings {
  /// #   type Item = String;
  /// #   const NAME: &'static str = "greeting";
  /// # }
  /// # let mut app = App::new(BootConfig { config_path: None, ..Default::default() });
  /// app.resources().add::<Greetings>("hello", "Hello!".into());
  /// ```
  pub fn resources(&mut self) -> &mut Resources {
    &mut self.resources
  }

  /// Register a tracer to monitor things
  pub fn tracer(&mut self, tracer: impl AppTracer + 'static) -> &mut Self {
    self.tracers.push(Box::new(tracer));
    self
  }

  /// What shuts down the computer, in place of [`shut_down_os`]. It's called once the app has stopped, after a
  /// [`ShutdownScope::OperatingSystem`] shutdown (the operator menu's "Shutdown", or `ctx.shutdown`). Use it when the
  /// computer needs something else, such as a different command or a signal to a power board.
  ///
  /// ```rust,no_run
  /// # use frontbox_core::prelude::*;
  /// # let mut app = App::new(BootConfig::default());
  /// app.on_os_shutdown(|| {
  ///   let _ = std::process::Command::new("systemctl").arg("poweroff").status();
  /// });
  /// ```
  pub fn on_os_shutdown(&mut self, shut_down: impl FnOnce() + Send + 'static) -> &mut Self {
    self.os_shutdown = Box::new(shut_down);
    self
  }

  pub fn configure(mut self, config_fn: impl FnOnce(&mut Self)) -> Self {
    config_fn(&mut self);
    self
  }

  /// What the app is built from, for test support that runs it without a platform
  #[cfg(any(test, feature = "testing"))]
  pub(crate) fn into_parts(self) -> AppParts {
    AppParts {
      systems: self.systems,
      configs: self.configs,
      boot_config: self.boot_config,
      routines: self.routines,
      planes: self.planes,
      resources: self.resources,
    }
  }

  pub async fn run(mut self) {
    let app_config = AppConfig {
      planes: std::mem::take(&mut self.planes),
      resources: Arc::new(std::mem::take(&mut self.resources)),
      ..AppConfig::from_boot_config(&self.boot_config)
    };
    let (app_sender, app_receiver) = mpsc::unbounded_channel::<AppMessage>();
    let (tracer_ctl_sender, tracer_ctl_receiver) = mpsc::unbounded_channel::<TracerControlEvent>();

    self.configs.app_sender = Some(app_sender.clone());

    if let Some(path) = self.boot_config.config_path.clone() {
      self.configs.begin_save_task(path);
    }

    // opened before tracers start, so they can read history from it
    let metrics_db = self.boot_config.metrics_path.as_ref().and_then(|path| {
      MetricsDb::open(path)
        .inspect_err(|e| log::error!(target: "frontbox::app", "Failed to open metrics store at {}: {e}", path.display()))
        .ok()
    });

    let (mut app_state, machine_sender) = match self.boot_config.platform {
      Platform::Neuron { .. } => {
        let (mut machine, mut hardware) =
          neuron::Neuron::boot(self.boot_config, app_sender.clone()).await;

        app_config
          .planes
          .iter()
          .for_each(|plane| hardware.lights.add_plane(plane.plane));
        self.tracers.iter_mut().for_each(|tr| {
          tr.init(
            &hardware,
            &app_config,
            tracer_ctl_sender.clone(),
            metrics_db.clone(),
          )
        });
        let state = AppState::from_hardware(hardware, self.configs, app_config);
        machine.on_pre_run(&state).await;

        let machine_sender = machine.sender();
        tokio::spawn(async move {
          machine.run().await;
        });

        (state, machine_sender)
      }
      Platform::Virtual => {
        let (mut machine, mut hardware) =
          vm::VirtualMachine::boot(self.boot_config, app_sender.clone()).await;

        app_config
          .planes
          .iter()
          .for_each(|plane| hardware.lights.add_plane(plane.plane));
        self.tracers.iter_mut().for_each(|tr| {
          tr.init(
            &hardware,
            &app_config,
            tracer_ctl_sender.clone(),
            metrics_db.clone(),
          )
        });
        let state = AppState::from_hardware(hardware, self.configs, app_config);
        machine.on_pre_run(&state).await;

        let machine_sender = machine.sender();
        tokio::spawn(async move {
          machine.run().await;
        });

        (state, machine_sender)
      }
    };

    app_state.traced = !self.tracers.is_empty();
    if let Some(db) = metrics_db {
      warn_if_clock_is_behind(&db);
      app_state.metrics.read_from(db.clone());
      app_state.metrics.begin_store_task(db);
    }

    let emergency_stop = EmergencyStop::new(machine_sender.clone(), &app_state);

    // These systems need to appear first because other systems expect them to be present on startup
    let bridge = SystemContainer::new(MachineSystem::new(machine_sender, app_sender.clone()));
    let machine_system_id = bridge.id();
    self.systems.insert(0, bridge);
    self
      .systems
      .push(SystemContainer::new(WatchdogSystem::new()));
    self
      .systems
      .push(SystemContainer::new(PowerFilterSystem::new()));
    self
      .systems
      .push(SystemContainer::new(DependencyCheckSystem::new()));

    log::debug!(target: "frontbox::app", "Starting main run loop");
    let run = run_loop::RunLoop::run(
      app_state,
      self.systems,
      self.tracers,
      app_sender,
      app_receiver,
      tracer_ctl_receiver,
      machine_system_id,
      Routines::new(self.routines),
    );

    // A panic in a system's handler is caught in the run loop. One that gets here came from the framework itself, so
    // nothing is left to run the game: leave the machine powered down and dark rather than frozen, then carry on
    // unwinding.
    match AssertUnwindSafe(run).catch_unwind().await {
      Ok(ShutdownScope::OperatingSystem) => (self.os_shutdown)(),
      Ok(ShutdownScope::Process) => {}
      Err(payload) => {
        log::error!(
          target: "frontbox::app",
          "💥 Run loop panicked: {}. Powering down the machine.",
          crate::systems::panic_message(payload.as_ref())
        );
        emergency_stop.run().await;
        std::panic::resume_unwind(payload);
      }
    }
  }
}

/// Shuts down the computer with its operating system's own command, which is what an [`App`] does unless
/// [`App::on_os_shutdown`] gives it something else:
///
/// - Windows: `shutdown /s /t 0`
/// - macOS: asks System Events to shut down
/// - Anything else (Linux): `sudo shutdown -h now`, so the user running the game must be allowed to run it without a
///   password
pub fn shut_down_os() {
  let (program, args): (&str, &[&str]) = if cfg!(target_os = "windows") {
    ("shutdown", &["/s", "/t", "0"])
  } else if cfg!(target_os = "macos") {
    (
      "osascript",
      &["-e", "tell application \"System Events\" to shut down"],
    )
  } else {
    ("sudo", &["shutdown", "-h", "now"])
  };
  match std::process::Command::new(program).args(args).status() {
    Ok(status) if status.success() => {}
    Ok(status) => {
      log::error!(target: "frontbox::app", "Shutting down the computer with `{program}` failed: {status}")
    }
    Err(e) => {
      log::error!(target: "frontbox::app", "Failed to run `{program}` to shut down the computer: {e}")
    }
  }
}

/// Logs a warning when the clock is earlier than the metrics were last written: it has gone back, as a computer with no
/// clock that keeps time while it's off does when it boots without a network. Metrics recorded now land on the wrong
/// days until the clock is set with the operating system's own tools.
fn warn_if_clock_is_behind(db: &MetricsDb) {
  let last_written = match db.last_written() {
    Ok(Some(last_written)) => UNIX_EPOCH + Duration::from_millis(last_written),
    Ok(None) => return,
    Err(e) => {
      log::error!(target: "frontbox::metrics", "Unable to read when the metrics were last written: {e}");
      return;
    }
  };
  if let Ok(behind) = last_written.duration_since(SystemTime::now()) {
    let behind = Duration::from_secs(behind.as_secs());
    log::warn!(
      target: "frontbox::metrics",
      "The clock is behind: metrics were last written at {}, {} from now. Set the clock with the operating system, or \
      metrics land on the wrong days",
      humantime::format_rfc3339_seconds(last_written),
      humantime::format_duration(behind),
    );
  }
}

/// An [`App`] taken apart, from [`App::into_parts`]
#[cfg(any(test, feature = "testing"))]
pub(crate) struct AppParts {
  pub systems: Vec<SystemContainer>,
  pub configs: ConfigCollection,
  pub boot_config: BootConfig,
  pub routines: HashMap<TypeId, RoutineDefinition>,
  pub planes: Vec<AppPlane>,
  pub resources: Resources,
}
