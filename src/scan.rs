use crate::{config, serial::scan_serial_settings};
use abl_evcc_lib::{protocol as proto, tokio_async::AsyncAsciiClient, Address};
use anyhow::{bail, Context, Result};
use device_daemon_core::{
    minimum_serial_delay,
    scan::{self, AddressPlan, ConfigureResult, ScanProfile, SerialProbe, SerialSettings},
    tcp_scan::{self, TcpProbe, TcpScanProfile},
    SerialFraming,
};
use log::{debug, warn};
use std::time::Duration;

pub async fn run(
    connection: &config::ResolvedConnection,
    max_address: u8,
    force: bool,
    timeout: Duration,
    delay: Duration,
) -> Result<()> {
    match connection {
        config::ResolvedConnection::Serial {
            device, framing, ..
        } => scan_serial(device, *framing, max_address, force, timeout, delay).await,
        config::ResolvedConnection::Tcp { address, slave } => {
            let mut client =
                AsyncAsciiClient::connect_tcp(&address.to_string(), *slave, timeout, delay).await?;
            scan_tcp(&mut client, max_address, force, delay).await
        }
    }
}

async fn scan_serial(
    device: &str,
    default_parity: crate::commandline::ParityAndStopBit,
    max_address: u8,
    force: bool,
    timeout: Duration,
    delay: Duration,
) -> Result<()> {
    if !(Address::MIN_MODBUS..=Address::MAX_MODBUS).contains(&max_address) {
        bail!(
            "Maximum scan address must be in range {}..={}, got {max_address}",
            Address::MIN_MODBUS,
            Address::MAX_MODBUS
        );
    }
    if !confirm_only_one_module_connected(force).await? {
        println!("Serial scan aborted by user.");
        return Ok(());
    }

    println!("Starting serial bus scan on {device} (max address: {max_address})...");

    let default_baud = proto::BaudRate::default();
    let default_serial = scan_serial_settings(default_baud, default_parity);
    let supported_serial = proto::BaudRate::ALL
        .into_iter()
        .flat_map(|baud| {
            crate::commandline::ParityAndStopBit::ALL
                .into_iter()
                .map(move |parity| scan_serial_settings(baud, parity))
        })
        .collect::<Vec<_>>();
    let minimum_delay = supported_serial
        .iter()
        .map(|settings| minimum_serial_delay(settings.baud_rate, SerialFraming::ModbusAscii))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .max()
        .unwrap_or_default();
    let delay_between_probes = delay.max(minimum_delay);
    if delay < minimum_delay {
        warn!(
            "Serial scan delay {delay:?} is below the scan minimum {minimum_delay:?}; using the minimum"
        );
    }

    let profile = ScanProfile {
        default_serial,
        supported_serial,
        addresses: AddressPlan::from_range(
            proto::Address::MIN_MODBUS,
            max_address,
            Some(*proto::Address::default()),
            Some(proto::Address::BROADCAST),
            &[*proto::Address::default()],
        ),
        operation_timeout: timeout
            .saturating_mul(6)
            .saturating_add(delay_between_probes)
            .saturating_add(Duration::from_millis(250)),
        delay_between_probes,
        stop_after_first_match: true,
    };
    let mut probe = AblSerialProbe::new(device, timeout, delay_between_probes, default_serial);
    let (shutdown_receiver, signal_task) = scan::ctrl_c_shutdown();
    let scan_result = scan::scan(&profile, &mut probe, shutdown_receiver).await;
    scan::stop_signal_task(signal_task).await;
    let report = scan_result?;

    if report.cancelled {
        println!("Serial scan cancelled.");
        return Ok(());
    }
    if let Some(found) = report.matches.first() {
        println!(
            "SUCCESS!\n  Device found with Modbus Slave ID: {}\n  Serial settings: {} Bd, {}\n  Firmware Revision: {}\n  PCBA Version: {}",
            found.address,
            found.serial.baud_rate,
            found.serial.label(),
            found.details.firmware.firmware_revision(),
            found.details.firmware.pcba_version
        );
        let client = probe
            .client
            .as_mut()
            .context("Matched serial scan configuration is no longer open")?;
        if let Ok(status) = client.read_status().await {
            println!(
                "  Vehicle / Charger Status: {status:?} ({})",
                status.as_char()
            );
        }
        if let Ok(settings) = client.read_modbus_settings().await {
            println!("  Modbus Settings: {settings}");
        }
        return Ok(());
    }

    bail!("No ABL eMH1 wallbox detected on {device} across tested baud rates and addresses 0..={max_address}.");
}

#[derive(Clone, Copy)]
struct ScanDetails {
    firmware: proto::Evcc2Firmware,
}

struct AblSerialProbe<'a> {
    device: &'a str,
    timeout: Duration,
    delay: Duration,
    default_settings: SerialSettings,
    current_settings: Option<SerialSettings>,
    client: Option<AsyncAsciiClient>,
}

impl<'a> AblSerialProbe<'a> {
    fn new(
        device: &'a str,
        timeout: Duration,
        delay: Duration,
        default_settings: SerialSettings,
    ) -> Self {
        Self {
            device,
            timeout,
            delay,
            default_settings,
            current_settings: None,
            client: None,
        }
    }
}

#[async_trait::async_trait]
impl SerialProbe for AblSerialProbe<'_> {
    type Match = ScanDetails;

    async fn configure(&mut self, settings: SerialSettings) -> Result<ConfigureResult> {
        if settings != self.default_settings {
            println!(
                "Testing configuration: {} Bd, {} ...",
                settings.baud_rate,
                settings.label()
            );
        }
        let (parity, stop_bits) = (settings.tokio_parity(), settings.tokio_stop_bits());
        match AsyncAsciiClient::connect_serial(
            self.device,
            settings.baud_rate,
            parity,
            stop_bits,
            1,
            self.timeout,
            self.delay,
        ) {
            Ok(client) => {
                self.client = Some(client);
                self.current_settings = Some(settings);
                Ok(ConfigureResult::Ready)
            }
            Err(error) => {
                self.client = None;
                self.current_settings = None;
                debug!(
                    "Failed to configure serial scan settings {} Bd {:?}: {error}",
                    settings.baud_rate, settings.parity
                );
                if settings == self.default_settings {
                    println!("failed to open serial port.");
                }
                Ok(ConfigureResult::Unsupported)
            }
        }
    }

    async fn probe(&mut self, address: u8) -> Result<Option<Self::Match>> {
        let settings = self
            .current_settings
            .context("Serial scan probe is not configured")?;
        scan::print_probe_progress(format_args!(
            "Checking {} Bd, {}, Slave ID {address} ... ",
            settings.baud_rate,
            settings.label()
        ))?;
        let client = self
            .client
            .as_mut()
            .context("Serial scan probe is not configured")?;
        client.set_slave_id(address);
        match client.read_firmware().await {
            Ok(firmware) => Ok(Some(ScanDetails { firmware })),
            Err(error) => {
                debug!("No response from serial address {address}: {error}");
                scan::print_no_response();
                Ok(None)
            }
        }
    }
}

async fn scan_tcp(
    client: &mut AsyncAsciiClient,
    max_address: u8,
    force: bool,
    delay: Duration,
) -> Result<()> {
    if max_address > proto::Address::MAX_MODBUS {
        bail!(
            "Maximum TCP scan address must not exceed {}, got {max_address}",
            proto::Address::MAX_MODBUS
        );
    }
    if !confirm_only_one_module_connected(force).await? {
        println!("TCP scan aborted by user.");
        return Ok(());
    }

    println!("Starting TCP slave ID scan (max address: {max_address})...");
    let profile = TcpScanProfile {
        default_address: Some(*proto::Address::default()),
        broadcast_address: Some(proto::Address::BROADCAST),
        addresses: (proto::Address::MIN_MODBUS..=proto::Address::MAX_MODBUS)
            .take_while(|address| *address <= max_address)
            .filter(|address| *address != *proto::Address::default())
            .collect(),
        operation_timeout: client.timeout().saturating_mul(3).saturating_add(delay),
        delay_between_probes: delay,
        stop_after_first_match: true,
    };
    let mut probe = AblTcpProbe { client };
    let (shutdown_receiver, signal_task) = scan::ctrl_c_shutdown();
    let scan_result = tcp_scan::scan(&profile, &mut probe, shutdown_receiver).await;
    scan::stop_signal_task(signal_task).await;
    let report = scan_result?;
    if report.cancelled {
        println!("TCP scan cancelled.");
        return Ok(());
    }
    if let Some(found) = report.matches.first() {
        println!("SUCCESS!");
        println!("  Device found with Modbus Slave ID: {}", found.address);
        println!("  Firmware Revision: {}", found.details.firmware_revision());
        println!("  PCBA Version: {}", found.details.pcba_version);
        probe.client.set_slave_id(found.address);
        if let Ok(status) = probe.client.read_status().await {
            println!(
                "  Vehicle / Charger Status: {status:?} ({})",
                status.as_char()
            );
        }
        if let Ok(settings) = probe.client.read_modbus_settings().await {
            println!("  Modbus Settings: {settings}");
        }
        return Ok(());
    }

    bail!("No ABL eMH1 wallbox detected across addresses 0..={max_address}.");
}

struct AblTcpProbe<'a> {
    client: &'a mut AsyncAsciiClient,
}

#[async_trait::async_trait]
impl TcpProbe for AblTcpProbe<'_> {
    type Match = proto::Evcc2Firmware;

    async fn probe(&mut self, address: u8) -> Result<Option<Self::Match>> {
        scan::print_probe_progress(format_args!("Checking Slave ID {address} ... "))?;
        self.client.set_slave_id(address);
        match self.client.read_firmware().await {
            Ok(firmware) => Ok(Some(firmware)),
            Err(error) => {
                debug!("No response from TCP slave ID {address}: {error}");
                scan::print_no_response();
                Ok(None)
            }
        }
    }
}

async fn confirm_only_one_module_connected(force: bool) -> Result<bool> {
    if force {
        return Ok(true);
    }
    println!(
        "WARNING: This scan operation should only be performed if a SINGLE ABL eMH1 wallbox\n\
         is connected to the Modbus RS485 bus segment.\n\
         Multiple devices on the same bus without known IDs may lead to communication collisions."
    );
    scan::confirm_yes_no(
        "Do you want to continue with this understanding? [y/N]: ",
        None,
    )
    .await
}
