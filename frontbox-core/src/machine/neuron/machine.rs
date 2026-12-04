use std::time::{Duration, Instant};

use itertools::Itertools;

use crate::machine::driver_triggers::DriverTriggers;
use crate::machine::neuron::BootError;
use crate::machine::neuron::boot::{self, NeuronSetup};
use crate::machine::serial_interface::{SerialError, SerialInterface};
use crate::machine::*;
use crate::prelude::app_message::AppMessage;
use crate::prelude::*;
use fast_protocol::*;
use tokio::sync::mpsc;

/// Handles serial port communication in an lightweight task
pub struct Neuron {
  io_port: SerialInterface,
  exp_port: SerialInterface,
  /// To bring the hardware up again after the connection is lost
  setup: NeuronSetup,
  app_sender: mpsc::UnboundedSender<AppMessage>,
  machine_sender: mpsc::UnboundedSender<MachineMessage>,
  machine_receiver: mpsc::UnboundedReceiver<MachineMessage>,
  watchdog_interval: Duration,
  /// Failures in a row of the watchdog command being sent, to stop resending it after `WATCHDOG_ATTEMPTS`
  watchdog_failures: u32,
  /// When the hardware last took a watchdog renewal, to report how close it came to running out. None while the
  /// watchdog is off.
  watchdog_renewed: Option<Instant>,
  driver_triggers: DriverTriggers,
}

impl Neuron {
  /// How many times in a row a watchdog command is sent before giving up until the next one
  const WATCHDOG_ATTEMPTS: u32 = 3;
  /// A renewal this close to the watchdog running out is logged as a near miss
  const WATCHDOG_WARNING: Duration = Duration::from_millis(100);
  /// How long to wait after the first failed attempt to reconnect. It doubles with each failure, up to
  /// `RECONNECT_MAX_DELAY`.
  const RECONNECT_DELAY: Duration = Duration::from_millis(500);
  const RECONNECT_MAX_DELAY: Duration = Duration::from_secs(2);
  /// How long to wait for each answer while reading a power filter board. Lights wait for it as well.
  const PASSTHROUGH_TIMEOUT: Duration = Duration::from_millis(150);

  fn port_for(&mut self, port: MachinePort) -> &mut SerialInterface {
    match port {
      MachinePort::Io => &mut self.io_port,
      MachinePort::Exp => &mut self.exp_port,
    }
  }

  async fn process_messages(&mut self, msg: MachineMessage) {
    match msg {
      MachineMessage::WatchdogPing => {
        self
          .send_watchdog(
            WatchdogCommand::set(self.watchdog_interval),
            MachineMessage::WatchdogPing,
          )
          .await;
      }
      MachineMessage::WatchdogClear => {
        self
          .send_watchdog(WatchdogCommand::disable(), MachineMessage::WatchdogClear)
          .await;
      }
      MachineMessage::RefreshSwitchState => {
        self.refresh_switch_state().await;
      }
      MachineMessage::ConfigureDriver { driver_id, config } => {
        self.driver_triggers.cleared(driver_id);
        self
          .io_port
          .command(
            &ConfigureDriverCommand::new(driver_id, config),
            COMMAND_TIMEOUT,
          )
          .await
          .ok();
      }
      MachineMessage::UpdateDriverConfig { driver_id, config } => {
        self
          .io_port
          .command(
            &ConfigureDriverCommand::new(driver_id, config),
            COMMAND_TIMEOUT,
          )
          .await
          .ok();
        // DL disconnected the driver's switch, so put it back the way it was
        if let Some(trigger) = self.driver_triggers.restore(driver_id) {
          self.io_port.dispatch(&trigger).await;
        }
      }
      MachineMessage::TriggerDriver {
        driver_id,
        mode,
        switch,
      } => {
        self.driver_triggers.triggered(driver_id, mode, switch);
        self
          .io_port
          .dispatch(&TriggerDriverCommand::new(driver_id, mode, switch))
          .await;
      }
      MachineMessage::ReadPowerFilter { address } => {
        let reading = self.read_power_filter(address).await;
        self
          .app_sender
          .send(AppMessage::EmitEvent(
            None,
            EventBox::new(PowerFilterRead { address, reading }),
          ))
          .ok();
      }
      MachineMessage::Dispatch { port, command } => {
        let port = self.port_for(port);
        port.dispatch(&*command).await;
      }
      MachineMessage::Command {
        port,
        command,
        timeout,
      } => {
        let port = self.port_for(port);
        port.command(&*command, timeout).await.ok();
      }
    }
  }

  /// Read a power filter board through a passthrough to the breakout it's on. The passthrough is always closed after,
  /// so the port goes back to the expansion boards even if the board didn't answer, and each other board is made the
  /// active one in turn so it takes commands again. Nothing else is sent on the port in the meantime, so lights wait
  /// for it.
  async fn read_power_filter(&mut self, address: ExpAddress) -> Option<PowerFilterReading> {
    let Some(breakout) = address.breakout else {
      log::warn!(target: "frontbox::power_filter", "A power filter board is on a breakout, but {address} names none");
      return None;
    };
    let other_boards: Vec<u8> = self
      .setup
      .expansion_boards
      .iter()
      .filter(|board| board.breakout.is_none() && board.address != address.board_address)
      .map(|board| board.address)
      .unique()
      .collect();
    let port = &mut self.exp_port;
    port
      .dispatch(&SetActiveBoardCommand::new(address.board_address))
      .await;
    let opened = port
      .command(
        &OpenPassthroughCommand::new(breakout),
        Self::PASSTHROUGH_TIMEOUT,
      )
      .await;

    let reading = match opened {
      Ok(ProcessedResponse::Processed) => Self::query_power_filter(port)
        .await
        .inspect_err(|e| {
          log::debug!(target: "frontbox::power_filter", "The power filter board at {address} didn't answer: {e}")
        })
        .ok(),
      Ok(ProcessedResponse::Failed) => {
        log::debug!(target: "frontbox::power_filter", "Expansion board {:X} refused a passthrough to breakout {breakout}", address.board_address);
        None
      }
      Err(e) => {
        log::debug!(target: "frontbox::power_filter", "No answer opening a passthrough to {address}: {e}");
        None
      }
    };

    port.dispatch(&ClosePassthroughCommand).await;
    // After a passthrough on one board, the other boards ignore every command, even those addressed to them, until
    // one of them is made the active board. FAST doesn't document this; on firmware 0.48 a passthrough on the
    // Neuron (48) left an FP-EXP-0081 (84) dark until `EA:84`, after which both took commands again.
    for board_address in other_boards {
      port
        .dispatch(&SetActiveBoardCommand::new(board_address))
        .await;
    }
    reading
  }

  /// Ask a power filter board for its voltages, then its fuses, through an open passthrough. The fuses aren't asked
  /// for if the voltages get no answer, so a board that isn't there holds up the port only once.
  async fn query_power_filter(
    port: &mut SerialInterface,
  ) -> Result<PowerFilterReading, SerialError> {
    let voltages = port
      .query(&ReadVoltagesCommand, Self::PASSTHROUGH_TIMEOUT)
      .await?;
    let fuses = port
      .query(&ReadFusesCommand, Self::PASSTHROUGH_TIMEOUT)
      .await?;
    Ok(PowerFilterReading { voltages, fuses })
  }

  fn handle_event(app_sender: &mpsc::UnboundedSender<AppMessage>, event: EventResponse) {
    match event {
      EventResponse::Switch { switch_id, state } => {
        app_sender
          .send(AppMessage::SwitchStateChange(switch_id, state))
          .ok();
      }
    }
  }

  fn flush_queued_events(&mut self) {
    for event in self.io_port.take_queued_events() {
      Self::handle_event(&self.app_sender, event);
    }
  }

  async fn refresh_switch_state(&mut self) {
    match self
      .io_port
      .query(&ReportSwitchesCommand, Duration::from_millis(125))
      .await
    {
      Ok(resp) => {
        if let SwitchReportResponse::SwitchReport { switches } = resp {
          // Make sure all switch events are queued with the app run loop before sending the switch state report
          self.flush_queued_events();
          self
            .app_sender
            .send(AppMessage::SyncSwitchStates(switches))
            .ok();
        }
      }
      _ => {}
    }
  }

  /// Send a watchdog command. If it fails or times out, `again` is queued to send it again behind whatever else is
  /// waiting, as the watchdog is critical to keeping the machine running, up to `WATCHDOG_ATTEMPTS` times in a row.
  async fn send_watchdog(&mut self, cmd: WatchdogCommand, again: MachineMessage) {
    match self.io_port.query(&cmd, Duration::from_millis(100)).await {
      // the port is gone, so there's nothing to send it on
      Err(SerialError::Lost) => {}
      Ok(WatchdogResponse::Failed) | Err(SerialError::Response(_)) => {
        self.watchdog_failures += 1;
        if self.watchdog_failures < Self::WATCHDOG_ATTEMPTS {
          let _ = self.machine_sender.send(again);
        } else {
          log::warn!(
            target: "frontbox::machine",
            "🐶 The watchdog command failed {} times in a row, waiting for the next one",
            self.watchdog_failures
          );
          self.watchdog_failures = 0;
        }
      }
      Ok(_) => {
        self.watchdog_failures = 0;
        self.watchdog_taken(matches!(again, MachineMessage::WatchdogPing));
      }
    }
  }

  /// Note the hardware took a watchdog command, and report a renewal that came close to the watchdog running out, or
  /// came after it did. The run loop asks for one every so often, so a late one means either it or this task was held
  /// up; the run loop logs its own lateness, which tells the two apart.
  fn watchdog_taken(&mut self, renewed: bool) {
    let now = Instant::now();
    if let Some(last) = self.watchdog_renewed.filter(|_| renewed) {
      let gap = now - last;
      if gap >= self.watchdog_interval {
        log::error!(
          target: "frontbox::watchdog",
          "🐶 {:?} between watchdog renewals, past its {:?}, so the hardware cut power to the drivers",
          gap,
          self.watchdog_interval
        );
      } else if gap + Self::WATCHDOG_WARNING >= self.watchdog_interval {
        log::warn!(
          target: "frontbox::watchdog",
          "🐶 {:?} between watchdog renewals, {:?} short of its {:?}",
          gap,
          self.watchdog_interval - gap,
          self.watchdog_interval
        );
      }
    }
    self.watchdog_renewed = renewed.then_some(now);
  }

  /// Whether both ports are still connected. They're on the same USB connection, so losing either (e.g. because the
  /// cable was pulled) means the machine is gone.
  fn is_connected(&self) -> bool {
    self.io_port.is_connected() && self.exp_port.is_connected()
  }

  /// Read events and handle messages until a port is lost
  async fn run_connected(&mut self) {
    loop {
      tokio::select! {
        event = self.io_port.read_event() => match event {
          Ok(event) => Self::handle_event(&self.app_sender, event),
          Err(_) => return,
        },

        Some(msg) = self.machine_receiver.recv() => {
          self.process_messages(msg).await;
          self.flush_queued_events();
          if !self.is_connected() {
            return;
          }
        }
      }
    }
  }

  /// Bring the hardware up again, trying until it's back. What's sent in the meantime can't reach the hardware, so
  /// it's dropped: the app sends what the hardware needs again once it hears the machine reconnected. Returns the
  /// switch states read from the hardware, or the error if it no longer matches the configuration.
  async fn reconnect(&mut self) -> Result<Vec<SwitchState>, BootError> {
    // close both, so the device can come back under the same paths
    self.io_port.close();
    self.exp_port.close();

    let setup = &self.setup;
    let connecting = async {
      let mut delay = Self::RECONNECT_DELAY;
      let mut attempt = 1;
      loop {
        match boot::connect(setup).await {
          Ok(connection) => return Ok(connection),
          Err(e @ BootError::Misconfigured(_)) => return Err(e),
          Err(e) => {
            // the first failure says why, and the rest repeat it until the hardware is back
            // and again once in a while, so a machine that never comes back isn't silent
            if attempt == 1 || attempt % 12 == 0 {
              log::warn!(target: "frontbox::machine", "🔌 Couldn't reconnect to the machine ({e}), attempt {attempt}, retrying until it's back");
            } else {
              log::debug!(target: "frontbox::machine", "🔌 Couldn't reconnect to the machine ({e}), attempt {attempt}");
            }
            attempt += 1;
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Self::RECONNECT_MAX_DELAY);
          }
        }
      }
    };
    tokio::pin!(connecting);

    let receiver = &mut self.machine_receiver;
    let connection = loop {
      tokio::select! {
        result = &mut connecting => break result?,
        Some(_) = receiver.recv() => {}
      }
    };

    self.io_port = connection.io_port;
    self.exp_port = connection.exp_port;
    // the hardware may have lost power, which leaves every driver untriggered
    self.driver_triggers = DriverTriggers::default();
    self.watchdog_failures = 0;
    self.watchdog_renewed = None;
    while self.machine_receiver.try_recv().is_ok() {}

    Ok(connection.switch_states)
  }
}

impl Machine for Neuron {
  fn sender(&self) -> mpsc::UnboundedSender<MachineMessage> {
    self.machine_sender.clone()
  }

  async fn on_pre_run(&mut self, state: &AppState) {
    boot::retry!(boot::configure_drivers(&mut self.io_port, state))
      .unwrap_or_else(boot::boot_failed);
  }

  async fn run(&mut self) {
    loop {
      self.run_connected().await;

      log::error!(target: "frontbox::machine", "🔌 Lost the connection to the machine, reconnecting...");
      self.app_sender.send(AppMessage::MachineDisconnected).ok();

      match self.reconnect().await {
        Ok(switch_states) => {
          log::info!(target: "frontbox::machine", "🔌 Reconnected to the machine");
          self
            .app_sender
            .send(AppMessage::MachineReconnected(switch_states))
            .ok();
        }
        Err(e) => {
          log::error!(
            target: "frontbox::machine",
            "🔌 The machine came back different from its configuration, shutting down: {e}"
          );
          self
            .app_sender
            .send(AppMessage::Shutdown(ShutdownScope::Process))
            .ok();
          // Nothing can reach the hardware any more. Keep draining what's sent so it doesn't pile up.
          while self.machine_receiver.recv().await.is_some() {}
          return;
        }
      }
    }
  }
}

impl MachineBoot for Neuron {
  type Machine = Neuron;

  async fn boot(
    boot_config: BootConfig,
    app_sender: mpsc::UnboundedSender<AppMessage>,
  ) -> (Neuron, Hardware)
  where
    Self: Sized,
  {
    let (io_net_port_path, exp_port_path) = match boot_config.platform {
      Platform::Neuron {
        io_net_port_path,
        exp_port_path,
        ..
      } => (io_net_port_path, exp_port_path),
      _ => panic!(
        "Neuron machine being launched, but not configured to run as Neuron (should be impossible)!"
      ),
    };

    let app_config = AppConfig::from_boot_config(&boot_config);
    let setup = NeuronSetup {
      io_net_port_path,
      exp_port_path,
      expansion_boards: Hardware::resolve_expansion_boards(&boot_config.exp_network.boards),
      io_network: boot_config.io_network,
    };

    let connection = boot::connect(&setup)
      .await
      .unwrap_or_else(boot::boot_failed);

    // Insert hardware definitions into store for systems to reference
    log::debug!(target: "frontbox::machine", "Initializing Store with hardware definitions");
    let hardware = Hardware::new(
      SwitchLookup::new(setup.io_network.switches.clone(), connection.switch_states),
      DriverLookup::new(setup.io_network.drivers.clone(), &setup.io_network.boards),
      LightLookup::new(&setup.expansion_boards, &setup.io_network.drivers),
      connection.io_network.boards,
      connection.expansion_boards,
    );

    let (machine_sender, machine_receiver) = mpsc::unbounded_channel::<MachineMessage>();
    let neuron = Self {
      io_port: connection.io_port,
      exp_port: connection.exp_port,
      setup,
      app_sender,
      machine_sender,
      machine_receiver,
      watchdog_interval: app_config.watchdog_interval.unwrap(),
      watchdog_failures: 0,
      watchdog_renewed: None,
      driver_triggers: DriverTriggers::default(),
    };

    (neuron, hardware)
  }
}
