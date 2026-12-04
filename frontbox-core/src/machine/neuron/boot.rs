use std::time::Duration;

use fast_protocol::exp::prelude::*;
use fast_protocol::net::prelude::*;
use fast_protocol::{FirmwareVersion, ProcessedResponse, SwitchState};
use itertools::Itertools;

use crate::machine::neuron::BootError;
use crate::machine::serial_interface::{SerialError, SerialInterface};
use crate::prelude::*;

const RETRY_DELAY: Duration = Duration::from_millis(500);
pub(crate) const MAX_RETRY_ATTEMPTS: u32 = 5;
pub const MAINBOARD_HANDSHAKE_ATTEMPTS: u32 = 60;
/// The oldest EXP board firmware frontbox runs on: boot configures every LED port with `ER:`, which needs 0.48
pub const MIN_EXP_FIRMWARE: FirmwareVersion = FirmwareVersion::new(0, 48);

/// Run a boot step until it succeeds, up to `MAX_RETRY_ATTEMPTS` times or the number given first
macro_rules! retry {
  ($step:expr) => {
    $crate::machine::neuron::boot::retry!($crate::machine::neuron::boot::MAX_RETRY_ATTEMPTS, $step)
  };
  ($max_attempts:expr, $step:expr) => {{
    let mut attempt = 1;
    loop {
      match $step.await {
        Ok(value) => break Ok(value),
        Err(error) => {
          match $crate::machine::neuron::boot::after_failed_attempt(error, attempt, $max_attempts)
            .await
          {
            Ok(()) => attempt += 1,
            Err(error) => break Err(error),
          }
        }
      }
    }
  }};
}
pub(crate) use retry;

/// After a boot step fails: wait to try it again, or give back the error if it's out of attempts or trying again won't
/// help
pub(crate) async fn after_failed_attempt(
  error: BootError,
  attempt: u32,
  max_attempts: u32,
) -> Result<(), BootError> {
  if !error.is_retryable() || attempt >= max_attempts {
    return Err(error);
  }
  log::warn!(target: "frontbox::machine::boot", "🥾 {error} (attempt {attempt} of {max_attempts}), retrying...");
  tokio::time::sleep(RETRY_DELAY).await;
  Ok(())
}

/// For the first boot, where there's no running game to fall back to: stop with the error
pub fn boot_failed<T>(error: BootError) -> T {
  panic!("🥾 {error}")
}

/// What's needed to bring up the hardware, kept to bring it up again after the connection is lost
pub struct NeuronSetup {
  pub io_net_port_path: &'static str,
  pub exp_port_path: &'static str,
  pub io_network: IoNetwork,
  pub expansion_boards: Vec<ResolvedExpansionBoard>,
}

/// The hardware brought up and ready to run, and what was read from it on the way
pub struct NeuronConnection {
  pub io_port: SerialInterface,
  pub exp_port: SerialInterface,
  pub io_network: ResolvedIoNetwork,
  /// The expansion boards as configured, with the firmware each board reported
  pub expansion_boards: Vec<ResolvedExpansionBoard>,
  pub switch_states: Vec<SwitchState>,
}

pub async fn connect(setup: &NeuronSetup) -> Result<NeuronConnection, BootError> {
  let mut io_port = open(setup.io_net_port_path).await?;
  retry!(MAINBOARD_HANDSHAKE_ATTEMPTS, handshake(&mut io_port))?;

  // Verify user-configuration and load firmware/board versions
  let io_network = retry!(resolve_io_network(&mut io_port, &setup.io_network))?;
  verify_watchdog(&mut io_port).await?;
  configure_switches(&mut io_port, &setup.io_network.switches).await;
  let switch_states = retry!(read_switch_states(&mut io_port))?;

  let mut exp_port = open(setup.exp_port_path).await?;
  let expansion_boards = retry!(verify_expansion_boards(
    &mut exp_port,
    &setup.expansion_boards
  ))?;
  retry!(reset_expansion_boards(
    &mut exp_port,
    &setup.expansion_boards
  ))?;
  configure_led_ports(&mut exp_port, &setup.expansion_boards).await;
  switch_on_leds(&mut exp_port, &setup.expansion_boards).await;

  // the steps that only warn carry on past a lost port, so check nothing was lost along the way
  if !io_port.is_connected() || !exp_port.is_connected() {
    return Err(BootError::PortLost {
      step: "Bringing up the hardware".into(),
    });
  }

  Ok(NeuronConnection {
    io_port,
    exp_port,
    io_network,
    expansion_boards,
    switch_states,
  })
}

async fn open(port_path: &'static str) -> Result<SerialInterface, BootError> {
  let port = SerialInterface::new(port_path)
    .await
    .map_err(|e| BootError::OpenFailed {
      port: port_path.into(),
      reason: format!("{e}. {}", serial_ports_present()),
    })?;
  log::info!(target: "frontbox::machine::boot", "🥾 Opened port {}", port_path);
  Ok(port)
}

/// The serial ports there are, and the device each `/dev/serial/by-id` name links to, for when a port won't open. USB
/// serial devices are numbered in the order they appear, so after a replug the machine may be under another number.
fn serial_ports_present() -> String {
  let mut ports: Vec<String> = std::fs::read_dir("/dev")
    .into_iter()
    .flatten()
    .flatten()
    .map(|entry| entry.file_name().to_string_lossy().into_owned())
    .filter(|name| name.starts_with("ttyACM") || name.starts_with("ttyUSB"))
    .map(|name| format!("/dev/{name}"))
    .collect();
  ports.sort();
  let mut by_id: Vec<String> = std::fs::read_dir("/dev/serial/by-id")
    .into_iter()
    .flatten()
    .flatten()
    .map(|entry| {
      let path = entry.path();
      match std::fs::read_link(&path) {
        Ok(target) => format!("{} -> {}", path.display(), target.display()),
        Err(_) => path.display().to_string(),
      }
    })
    .collect();
  by_id.sort();
  match (ports.is_empty(), by_id.is_empty()) {
    (true, true) => "No USB serial ports found".into(),
    _ => format!(
      "Serial ports: [{}], by id: [{}]",
      ports.join(", "),
      by_id.join(", ")
    ),
  }
}

/// Check the mainboard is ready to respond (ID), then set it up for this platform (CH). Run it with
/// `retry!(MAINBOARD_HANDSHAKE_ATTEMPTS, ..)` to wait for a mainboard that's still powering up.
pub async fn handshake(io_port: &mut SerialInterface) -> Result<String, BootError> {
  const STEP: &str = "Reaching the mainboard";
  let mainboard_name = match io_port
    .query(&IdCommand::new(), Duration::from_millis(500))
    .await
  {
    Ok(IdResponse::Report { mainboard_name, .. }) => mainboard_name,
    Ok(IdResponse::Failed) => return Err(BootError::Failed { step: STEP.into() }),
    Err(error) => {
      return Err(BootError::no_response(STEP.into(), error));
    }
  };

  // Initialize the mainboard with the right firmware
  let result = io_port
    .command(
      &ConfigureHardwareCommand::new(FastPlatform::Neuron.into(), Some(SwitchReporting::Verbose)),
      Duration::from_millis(500),
    )
    .await;
  if let Err(e) = BootError::processed(|| "Configuring the mainboard".into(), result) {
    log::warn!(target: "frontbox::machine::boot", "{e}");
  }

  log::info!(target: "frontbox::machine::boot", "🥾 Mainboard is ready");
  Ok(mainboard_name)
}

/// Verify the watchdog is responsive. Sometimes the first few commands will fail. Only gives up if the port is lost.
pub async fn verify_watchdog(io_port: &mut SerialInterface) -> Result<(), BootError> {
  loop {
    match io_port
      .query(
        &WatchdogCommand::set(Duration::from_millis(1250)),
        Duration::from_secs(1),
      )
      .await
    {
      Ok(WatchdogResponse::Processed) => {
        log::info!(target: "frontbox::machine::boot", "🥾 Watchdog is ready");
        return Ok(());
      }
      Err(SerialError::Lost) => {
        return Err(BootError::PortLost {
          step: "Verifying the watchdog".into(),
        });
      }
      _ => {
        tokio::time::sleep(Duration::from_millis(500)).await;
      }
    };
  }
}

pub async fn configure_switches(
  io_port: &mut SerialInterface,
  switches: &Vec<IoAddressed<SwitchDefinition>>,
) {
  for switch in switches {
    if let Some(config) = &switch.definition.config {
      let reporting = if config.inverted {
        SwitchReportingMode::ReportInverted
      } else {
        SwitchReportingMode::ReportNormal
      };
      log::info!(
        target: "frontbox::machine::boot",
        "Configuring switch {} with {:?}",
        switch.definition.name,
        config
      );
      let result = io_port
        .command(
          &ConfigureSwitchCommand::new(
            switch.id,
            reporting,
            config.debounce_close,
            config.debounce_open,
          ),
          Duration::from_millis(500),
        )
        .await;
      if let Err(e) = BootError::processed(
        || format!("Configuring switch {}", switch.definition.name),
        result,
      ) {
        log::warn!(target: "frontbox::machine::boot", "{e}");
      }
    }
  }
}

pub async fn configure_drivers(
  io_port: &mut SerialInterface,
  state: &AppState,
) -> Result<(), BootError> {
  for driver in state.drivers.values() {
    if let Some(mode) = state.drivers.mode(driver.name) {
      log::info!(target: "frontbox::machine::boot", "Configuring driver {} with {:?}", driver.name, mode);
      let result = io_port
        .command(
          &ConfigureDriverCommand::new(driver.id, mode.to_config(state)),
          Duration::from_millis(500),
        )
        .await;
      BootError::processed(|| format!("Configuring driver {}", driver.name), result)?;
      log::debug!(target: "frontbox::machine::boot", "Driver {} configured successfully", driver.name);
    }
  }
  Ok(())
}

/// Read the hardware state of all switches
pub async fn read_switch_states(
  io_port: &mut SerialInterface,
) -> Result<Vec<SwitchState>, BootError> {
  const STEP: &str = "Reading switch states";
  match io_port
    .query(&ReportSwitchesCommand, Duration::from_millis(2000))
    .await
  {
    Ok(SwitchReportResponse::SwitchReport { switches }) => Ok(switches),
    Ok(SwitchReportResponse::Failed) => Err(BootError::Failed { step: STEP.into() }),
    Err(error) => Err(BootError::no_response(STEP.into(), error)),
  }
}

/// Ask each expansion board for its model and firmware (ID), and stop if one isn't the model configured at its address
/// or its firmware is older than [`MIN_EXP_FIRMWARE`]. Breakouts aren't asked, as their firmware may not be EXP's.
/// Returns the boards with the firmware each reported.
pub async fn verify_expansion_boards(
  exp_port: &mut SerialInterface,
  expansion_boards: &[ResolvedExpansionBoard],
) -> Result<Vec<ResolvedExpansionBoard>, BootError> {
  let mut verified = Vec::with_capacity(expansion_boards.len());
  for board in expansion_boards {
    let mut board = board.clone();
    if board.breakout.is_none() {
      let address = board.address;
      let step = || format!("Identifying expansion board {address:X}");
      let response = exp_port
        .query(
          &IdCommand::exp(ExpAddress::new(address, None)),
          Duration::from_millis(500),
        )
        .await;
      match response {
        Ok(IdResponse::Report {
          mainboard_name,
          firmware_version,
          ..
        }) => {
          check_expansion_board(&board, &mainboard_name, &firmware_version, MIN_EXP_FIRMWARE)?;
          log::info!(
            target: "frontbox::machine::boot",
            "Confirmed expansion board {address:X} {mainboard_name} v{firmware_version}"
          );
          board.firmware_version = Some(firmware_version);
        }
        Ok(IdResponse::Failed) => return Err(BootError::Failed { step: step() }),
        Err(error) => return Err(BootError::no_response(step(), error)),
      }
    }
    verified.push(board);
  }
  Ok(verified)
}

/// Check what an expansion board said it is (ID) against its configuration: its model, if the model's name is known,
/// and that its firmware is at least `minimum`
fn check_expansion_board(
  board: &ResolvedExpansionBoard,
  name: &str,
  firmware_version: &str,
  minimum: FirmwareVersion,
) -> Result<(), BootError> {
  let address = board.address;
  if let Some(expected) = board.model.id_name()
    && name != expected
  {
    return Err(BootError::Misconfigured(format!(
      "Expansion board {address:X} is configured as {expected}, but the board there is {name}. Check its address jumpers and its definition"
    )));
  }
  let version = firmware_version.parse::<FirmwareVersion>().map_err(|_| {
    BootError::Misconfigured(format!(
      "Expansion board {address:X} ({name}) reports firmware \"{firmware_version}\", which isn't a version frontbox can check against {minimum}"
    ))
  })?;
  if version < minimum {
    return Err(BootError::Misconfigured(format!(
      "Expansion board {address:X} ({name}) has firmware {firmware_version}, and frontbox needs {minimum} or newer. Update its firmware"
    )));
  }
  Ok(())
}

pub async fn reset_expansion_boards(
  exp_port: &mut SerialInterface,
  expansion_boards: &Vec<ResolvedExpansionBoard>,
) -> Result<(), BootError> {
  for board in expansion_boards {
    reset_expansion_board(exp_port, board).await?;
  }
  Ok(())
}

pub async fn reset_expansion_board(
  exp_port: &mut SerialInterface,
  board: &ResolvedExpansionBoard,
) -> Result<(), BootError> {
  if board.breakout.is_none() {
    log::info!(target: "frontbox::machine::boot", "Resetting expansion board at address {:X}", board.address);
    let result = exp_port
      .command(
        &BoardResetCommand::new(board.address),
        Duration::from_millis(2000),
      )
      .await;
    BootError::processed(
      || {
        format!(
          "Resetting expansion board {:X} (is it configured correctly?)",
          board.address
        )
      },
      result,
    )?;
    log::debug!(target: "frontbox::machine::boot", "Expansion board {:X} reset successfully", board.address);
  }
  Ok(())
}

/// Query the I/O network to resolve actual hardware configurations (switch/driver counts, versions, etc) for each board
/// Verify that the actual hardware matches the user-defined configuration. This also loads firmware and PCB version for
/// cases where minimum supported versions need to be checked.
pub async fn resolve_io_network(
  io_port: &mut SerialInterface,
  io_network: &IoNetwork,
) -> Result<ResolvedIoNetwork, BootError> {
  let mut resolved_boards = Vec::new();

  for (id, board) in io_network.boards.iter().enumerate() {
    let step = || format!("Querying board info for {}", board.description);

    // query each board for its actual hardware configuration (switch/driver counts, version, etc)
    let response = io_port
      .query(&NodeNameCommand::new(id as u8), Duration::from_millis(500))
      .await;
    match response {
      Ok(NodeInfo::Success {
        node_id,
        name,
        board_revision,
        firmware_version,
        driver_count,
        switch_count,
      }) => {
        if driver_count != board.driver_count {
          return Err(BootError::Misconfigured(format!(
            "Driver count mismatch for board {}: expected {}, got {}. Boards may be misconfigured or inserted out of order",
            board.description, board.driver_count, driver_count,
          )));
        }
        if switch_count != board.switch_count {
          return Err(BootError::Misconfigured(format!(
            "Switch count mismatch for board {}: expected {}, got {}. Boards may be misconfigured or inserted out of order",
            board.description, board.switch_count, switch_count,
          )));
        }

        log::info!(
          target: "frontbox::machine::boot",
          "Confirmed I/O node board {} {} v{} ({})",
          node_id,
          name,
          firmware_version,
          board.description
        );

        resolved_boards.push(ResolvedIoBoard {
          node_id,
          description: board.description,
          name,
          firmware_version,
          board_revision,
          switch_count,
          driver_count,
          driver_voltage: board.driver_voltage,
        });
      }
      Ok(NodeInfo::Failed) => return Err(BootError::Failed { step: step() }),
      Err(error) => {
        return Err(BootError::no_response(step(), error));
      }
    }
  }

  Ok(ResolvedIoNetwork {
    boards: resolved_boards,
  })
}

/// Switch every LED on at black (RA), one breakout at a time, so the lights start dark and LEDs set from the color
/// table (RC) show. An EXP board keeps whether each LED is on apart from its color: a color sent directly (RA, RD)
/// switches an LED on, even black, but an entry of the table (RC, RI) only changes its color. A board switches its
/// LEDs off when it resets, so without this an LED only ever set by entry would stay dark.
pub async fn switch_on_leds(
  exp_port: &mut SerialInterface,
  expansion_boards: &Vec<ResolvedExpansionBoard>,
) {
  for address in expansion_boards.iter().flat_map(led_breakouts) {
    exp_port
      .dispatch(&SetAllLedsCommand::new(address, Rgb::black()))
      .await;
  }
}

/// The breakouts a board's LEDs are on: a port's breakout is its index / 4, as in `Hardware::resolve_expansion_boards`
fn led_breakouts(board: &ResolvedExpansionBoard) -> Vec<ExpAddress> {
  board
    .led_ports
    .iter()
    .enumerate()
    .filter(|(_, port)| port.length > 0)
    .map(|(port_index, _)| ExpAddress::new(board.address, Some(port_index as u8 / 4)))
    .dedup()
    .collect()
}

/// Configure the LED ports on every expansion board. A port that can't be configured only misaddresses its own LEDs,
/// so this warns rather than failing.
pub async fn configure_led_ports(
  exp_port: &mut SerialInterface,
  expansion_boards: &Vec<ResolvedExpansionBoard>,
) {
  for board in expansion_boards {
    for (port_index, led_port) in board.led_ports.iter().enumerate() {
      // Configure every port, even ones with no LEDs: an unconfigured port keeps its default range (32 LEDs at
      // 32 * port), which overlaps the ranges given to the ports after it and the board rejects those.
      configure_led_port(exp_port, board, port_index as u8, led_port.offset, led_port).await;
    }
  }
}

pub async fn configure_led_port(
  exp_port: &mut SerialInterface,
  board: &ResolvedExpansionBoard,
  port_index: u8,
  led_index_offset: u8,
  led_port: &ResolvedLedPort,
) {
  let cmd = ConfigureLedPortCommand::new(
    ExpAddress::new(board.address, board.breakout),
    port_index,
    led_port.led_type.clone(),
    led_index_offset,
    led_port.length,
  );
  // configure port/block
  match exp_port.command(&cmd, Duration::from_millis(250)).await {
    Ok(ProcessedResponse::Processed) => {
      log::debug!(
        target: "frontbox::machine::boot",
        "LED port {} on board {:X} configured with {} LEDs from {}",
        port_index + 1,
        board.address,
        led_port.length,
        led_index_offset
      );
    }
    Ok(ProcessedResponse::Failed) => {
      log::warn!(
        target: "frontbox::machine::boot",
        "LED port {} on board {:X} configuration ({} LEDs from {}) failed; its LEDs may be misaddressed",
        port_index + 1,
        board.address,
        led_port.length,
        led_index_offset
      );
    }
    Err(e) => {
      log::warn!(
        target: "frontbox::machine::boot",
        "Error configuring LED port {} on board {:X}: {}; its LEDs may be misaddressed",
        port_index + 1,
        board.address,
        e
      );
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn board() -> ResolvedExpansionBoard {
    Hardware::resolve_expansion_boards(&vec![ExpBoard::fp_exp0061(
      JumperState::Open,
      JumperState::Open,
    )])
    .remove(0)
  }

  const MINIMUM: FirmwareVersion = FirmwareVersion::new(0, 48);

  #[test]
  fn leds_are_switched_on_on_each_breakout_with_leds() {
    static LAMP: std::sync::LazyLock<LedDefinition> =
      std::sync::LazyLock::new(|| LedDefinition::single("boot_lamp").build());
    // ports 2 and 6 (numbered from 1) are on breakouts 0 and 1, and no other port has LEDs
    let board = Hardware::resolve_expansion_boards(&vec![
      ExpBoard::fp_exp0081(JumperState::Open, JumperState::Open)
        .wire_led_port(2, LedPort::ws2812().leds(vec![&LAMP]))
        .wire_led_port(6, LedPort::ws2812().leds(vec![&LAMP])),
    ])
    .remove(0);
    assert_eq!(
      led_breakouts(&board),
      [
        ExpAddress::new(board.address, Some(0)),
        ExpAddress::new(board.address, Some(1)),
      ]
    );
  }

  #[test]
  fn a_board_at_the_minimum_or_newer_passes() {
    assert!(check_expansion_board(&board(), "FP-EXP-0061", "0.48", MINIMUM).is_ok());
    assert!(check_expansion_board(&board(), "FP-EXP-0061", "1.02", MINIMUM).is_ok());
  }

  #[test]
  fn older_firmware_stops_boot() {
    let error = check_expansion_board(&board(), "FP-EXP-0061", "0.40", MINIMUM).unwrap_err();
    assert!(!error.is_retryable());
    assert_eq!(
      error.to_string(),
      "Expansion board 90 (FP-EXP-0061) has firmware 0.40, and frontbox needs 0.48 or newer. Update its firmware"
    );
  }

  #[test]
  fn another_model_at_the_address_stops_boot() {
    let error = check_expansion_board(&board(), "FP-EXP-0081", "0.48", MINIMUM).unwrap_err();
    assert!(!error.is_retryable());
    assert!(error.to_string().contains("configured as FP-EXP-0061"));
  }

  #[test]
  fn a_model_whose_name_isnt_known_isnt_checked() {
    let custom = Hardware::resolve_expansion_boards(&vec![ExpBoard::new(
      "88",
      Some(4),
      None,
      FastExpansionBoardModels::Custom,
    )])
    .remove(0);
    assert!(check_expansion_board(&custom, "anything", "0.48", MINIMUM).is_ok());
  }

  #[test]
  fn firmware_that_isnt_a_version_stops_boot() {
    let error = check_expansion_board(&board(), "FP-EXP-0061", "beta", MINIMUM).unwrap_err();
    assert!(!error.is_retryable());
  }
}
