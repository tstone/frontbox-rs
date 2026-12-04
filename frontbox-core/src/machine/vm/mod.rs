//! A machine with no hardware behind it. It keeps the state real hardware would in a [`VirtualHardware`], and answers
//! the app as the hardware would.

mod virtual_hardware;

use tokio::sync::mpsc;

use crate::machine::*;
use crate::prelude::app_message::AppMessage;
use crate::prelude::*;

pub use virtual_hardware::*;

pub struct VirtualMachine {
  hardware: VirtualHardware,
  app_sender: mpsc::UnboundedSender<AppMessage>,
  machine_sender: mpsc::UnboundedSender<MachineMessage>,
  machine_receiver: mpsc::UnboundedReceiver<MachineMessage>,
}

impl VirtualMachine {
  fn process_message(&mut self, msg: MachineMessage) {
    log_message(&msg);
    for reply in self.hardware.apply(&msg) {
      self.app_sender.send(reply).ok();
    }
  }
}

impl MachineBoot for VirtualMachine {
  type Machine = VirtualMachine;

  async fn boot(
    boot_config: BootConfig,
    app_sender: mpsc::UnboundedSender<AppMessage>,
  ) -> (Self::Machine, Hardware) {
    let (machine_sender, machine_receiver) = mpsc::unbounded_channel::<MachineMessage>();
    let virtual_hardware = VirtualHardware::new(&boot_config.io_network);
    let hardware = read_hardware(boot_config, &virtual_hardware);

    (
      Self {
        hardware: virtual_hardware,
        app_sender,
        machine_receiver,
        machine_sender,
      },
      hardware,
    )
  }
}

impl Machine for VirtualMachine {
  fn sender(&self) -> mpsc::UnboundedSender<MachineMessage> {
    self.machine_sender.clone()
  }

  async fn on_pre_run(&mut self, state: &AppState) {
    self.hardware.configure_drivers(state);
  }

  async fn run(&mut self) {
    while let Some(msg) = self.machine_receiver.recv().await {
      self.process_message(msg);
    }
  }
}

/// The app's view of the hardware the boot config describes, read from the virtual hardware at boot as it would be
/// from real boards
pub(crate) fn read_hardware(
  boot_config: BootConfig,
  virtual_hardware: &VirtualHardware,
) -> Hardware {
  let io_network_boards = boot_config
    .io_network
    .boards
    .iter()
    .enumerate()
    .map(|(idx, board)| ResolvedIoBoard {
      node_id: idx as u8,
      description: board.description,
      name: format!("Board {}", idx),
      firmware_version: "0.0.virtual".to_string(),
      board_revision: 0,
      switch_count: board.switch_count,
      driver_count: board.driver_count,
      driver_voltage: board.driver_voltage,
    })
    .collect::<Vec<_>>();

  let expansion_boards = Hardware::resolve_expansion_boards(&boot_config.exp_network.boards)
    .into_iter()
    .map(|board| ResolvedExpansionBoard {
      firmware_version: board.breakout.is_none().then(|| "0.0.virtual".to_string()),
      ..board
    })
    .collect::<Vec<_>>();

  Hardware::new(
    SwitchLookup::new(
      boot_config.io_network.switches,
      virtual_hardware.switch_report(),
    ),
    DriverLookup::new(
      boot_config.io_network.drivers.clone(),
      &boot_config.io_network.boards,
    ),
    LightLookup::new(&expansion_boards, &boot_config.io_network.drivers),
    io_network_boards,
    expansion_boards,
  )
}

fn log_message(msg: &MachineMessage) {
  match msg {
    MachineMessage::Dispatch { port, command } => {
      log::info!(target: "frontbox::machine::vm", "VM: Dispatch on {:?} => {:?}", port, command);
    }
    MachineMessage::Command { port, command, .. } => {
      log::info!(target: "frontbox::machine::vm", "VM: Request on {:?} => {:?}", port, command);
    }
    MachineMessage::ConfigureDriver { driver_id, config }
    | MachineMessage::UpdateDriverConfig { driver_id, config } => {
      log::info!(target: "frontbox::machine::vm", "VM: Configure driver {} => {:?}", driver_id, config);
    }
    MachineMessage::TriggerDriver {
      driver_id,
      mode,
      switch,
    } => {
      log::info!(target: "frontbox::machine::vm", "VM: Trigger driver {} => {:?} {:?}", driver_id, mode, switch);
    }
    _ => {} // watchdog, switch refresh
  }
}
