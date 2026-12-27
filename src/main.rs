use abl_evcc_lib::{protocol as proto, tokio_async::AsyncAsciiClient};
use anyhow::{Context, Result};
use clap::Parser;
use device_daemon_core::service::ServiceAction as CoreServiceAction;
use log::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

mod commandline;
mod config;
mod daemon;
mod mqtt;
mod scan;
mod serial;

/// Calculates the minimum serial inter-frame delay based on baud rate (minimum 3.5 character times).
/// Reference: <https://minimalmodbus.readthedocs.io/en/stable/serialcommunication.html#timing-of-the-serial-communications>
pub fn minimum_serial_delay(baud_rate: u32) -> Duration {
    // Timing of serial communications (minimum 3.5 character times)
    let rate = baud_rate as f64;
    let bit_time = Duration::from_secs_f64(1.0 / rate);
    let char_time = bit_time * 11;
    let result = Duration::from_millis((char_time.as_secs_f64() * 3.5 * 1_000.0) as u64);
    let min_duration = Duration::from_micros(1_750);
    if result < min_duration {
        min_duration
    } else {
        result
    }
}

pub fn check_serial_delay(delay: Duration, baud_rate: u32) -> Duration {
    let min_delay = minimum_serial_delay(baud_rate);
    if delay < min_delay {
        warn!(
            "Your serial delay of {delay:?} is below the minimum delay of {min_delay:?}, fallback to minimum"
        );
        return min_delay;
    }
    delay
}

async fn handle_commands(
    client: &mut AsyncAsciiClient,
    command: Option<&commandline::Commands>,
    delay: Duration,
    no_json: bool,
    config: &config::Config,
) -> Result<()> {
    let Some(command) = command else {
        return run_daemon(client, config, delay, no_json, None, None, None).await;
    };

    match command {
        commandline::Commands::Daemon {
            poll_interval,
            format,
            mode,
        } => {
            run_daemon(
                client,
                config,
                delay,
                no_json,
                *poll_interval,
                *format,
                mode.clone(),
            )
            .await?;
        }
        commandline::Commands::ReadAll => {
            let fw = client.read_firmware().await.ok();
            let flags = client.read_system_flags().await.ok();
            let meas = client
                .read_measurements()
                .await
                .with_context(|| "Cannot read measurements and status from wallbox")?;
            if no_json {
                if let Some(f) = &fw {
                    println!("--- Controller Info ---");
                    println!("{f}\n");
                }
                if let Some(fl) = &flags {
                    println!("--- System Flags ---");
                    println!("{fl}\n");
                }
                println!("--- Measurements & Status ---");
                println!("{meas}");
            } else {
                #[derive(serde::Serialize)]
                struct FullReport {
                    #[serde(skip_serializing_if = "Option::is_none")]
                    firmware: Option<proto::Evcc2Firmware>,
                    #[serde(skip_serializing_if = "Option::is_none")]
                    system_flags: Option<proto::Evcc2SystemFlags>,
                    measurements: proto::Evcc2Measurements,
                }
                let report = FullReport {
                    firmware: fw,
                    system_flags: flags,
                    measurements: meas,
                };
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
        }
        commandline::Commands::ReadStatus => {
            let status = client
                .read_status()
                .await
                .with_context(|| "Cannot read vehicle charging status")?;
            if no_json {
                println!("{status}");
            } else {
                println!("{}", serde_json::to_string_pretty(&status)?);
            }
        }
        commandline::Commands::ReadCurrent => {
            let (amperes, duty) = client
                .read_configured_current()
                .await
                .with_context(|| "Cannot read configured current")?;
            if no_json {
                println!(
                    "Configured Charging Current: {:.1}A (Duty Cycle: {:.1}%)",
                    amperes,
                    duty as f32 / 10.0
                );
            } else {
                let json = serde_json::json!({
                    "current_amperes": amperes,
                    "duty_cycle_permille": duty,
                    "duty_cycle_percent": duty as f32 / 10.0,
                    "enabled": amperes >= 6.0
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            }
        }
        commandline::Commands::SetCurrent { amperes, force } => {
            if *amperes == 0.0 && !force {
                eprintln!("Warning: Setting charging current to 0A will immediately halt active charging.");
                eprintln!("Pass --force to skip confirmation. Continue? [y/N]");
                if !confirm_yes().await? {
                    eprintln!("Operation cancelled.");
                    return Ok(());
                }
            }
            client
                .set_current(*amperes)
                .await
                .with_context(|| format!("Cannot set charging current to {amperes:.1}A"))?;
            if *amperes == 0.0 {
                println!("Charging current disabled / stopped (0A).");
            } else {
                let effective_power = (*amperes * 3.0 * 230.0).round() as u32;
                println!(
                    "Charging current successfully set to: {:.1}A per phase (Total 3-phase power: {}W)",
                    amperes, effective_power
                );
            }
        }
        commandline::Commands::SetPower { watts, force } => {
            let amps = proto::power_watts_to_amperes(*watts);
            if amps == 0.0 && !force {
                eprintln!(
                    "Warning: Setting charging power to 0W will immediately halt active charging."
                );
                eprintln!("Pass --force to skip confirmation. Continue? [y/N]");
                if !confirm_yes().await? {
                    eprintln!("Operation cancelled.");
                    return Ok(());
                }
            }
            client
                .set_current(amps)
                .await
                .with_context(|| format!("Cannot set charging power to {watts}W ({amps:.1}A)"))?;
            if amps == 0.0 {
                println!("Charging power disabled / stopped (0W / 0A).");
            } else {
                let effective_power = (amps * 3.0 * 230.0).round() as u32;
                println!(
                    "Charging power {}W (3-phase) successfully converted and set to: {:.1}A per phase (effective power: {}W).",
                    watts, amps, effective_power
                );
            }
        }
        commandline::Commands::ReadCurrents => {
            let meas = client
                .read_measurements()
                .await
                .with_context(|| "Cannot read phase currents")?;
            if no_json {
                println!("Current L1: {:.1} A", meas.current_l1_amperes);
                println!("Current L2: {:.1} A", meas.current_l2_amperes);
                println!("Current L3: {:.1} A", meas.current_l3_amperes);
                println!("Total Active Power: {:.1} W", meas.total_power_watts);
            } else {
                let json = serde_json::json!({
                    "current_l1": meas.current_l1_amperes,
                    "current_l2": meas.current_l2_amperes,
                    "current_l3": meas.current_l3_amperes,
                    "power_watts": meas.total_power_watts
                });
                println!("{}", serde_json::to_string_pretty(&json)?);
            }
        }
        commandline::Commands::ReadFirmware => {
            let fw = client
                .read_firmware()
                .await
                .with_context(|| "Cannot read firmware information")?;
            if no_json {
                println!("{fw}");
            } else {
                println!("{}", serde_json::to_string_pretty(&fw)?);
            }
        }
        commandline::Commands::ReadSystemFlags => {
            let flags = client
                .read_system_flags()
                .await
                .with_context(|| "Cannot read system flags")?;
            if no_json {
                println!("{flags}");
            } else {
                println!("{}", serde_json::to_string_pretty(&flags)?);
            }
        }
        commandline::Commands::ReadModbusSettings => {
            let settings = client
                .read_modbus_settings()
                .await
                .with_context(|| "Cannot read Modbus settings")?;
            if no_json {
                println!("{settings}");
            } else {
                println!("{}", serde_json::to_string_pretty(&settings)?);
            }
        }
        commandline::Commands::Reset { force } => {
            if !force {
                eprintln!("CRITICAL WARNING: Resetting the wallbox charge controller may interrupt active charging sessions!");
                eprintln!(
                    "Pass --force to skip confirmation. Are you sure you want to proceed? [y/N]"
                );
                if !confirm_yes().await? {
                    eprintln!("Operation cancelled.");
                    return Ok(());
                }
            }
            println!("Sending reset command to wallbox charge controller...");
            client
                .reset()
                .await
                .with_context(|| "Failed to reset charge controller")?;
            println!("Reset command acknowledged.");
        }
        commandline::Commands::Enable { amperes, power } => {
            let amps = if let Some(p) = power {
                let converted = proto::power_watts_to_amperes(*p);
                println!(
                    "Converted power {}W (3-phase) to {:.1}A per phase.",
                    p, converted
                );
                converted
            } else {
                *amperes
            };
            client
                .enable(Some(amps))
                .await
                .with_context(|| format!("Cannot enable charging at {amps:.1}A"))?;
            println!("Charging successfully enabled at {:.1}A per phase.", amps);
        }
        commandline::Commands::Disable { force } => {
            if !force {
                eprintln!(
                    "Warning: Disabling charging will cut power and stop the charging session!"
                );
                eprintln!("Pass --force to skip confirmation. Continue? [y/N]");
                if !confirm_yes().await? {
                    eprintln!("Operation cancelled.");
                    return Ok(());
                }
            }
            client
                .disable()
                .await
                .with_context(|| "Cannot disable charging")?;
            println!("Charging successfully disabled / halted.");
        }
        commandline::Commands::WakeUp => {
            println!("Sending wake-up sequence to vehicle (cycling state E0 -> A1)...");
            client
                .wake_up()
                .await
                .with_context(|| "Failed to execute wake-up sequence")?;
            println!("Wake-up sequence completed.");
        }
        commandline::Commands::Scan { max_address, force } => {
            scan::handle_tcp_scan(client, *max_address, *force, delay).await?;
        }
    }
    Ok(())
}

async fn run_daemon(
    client: &mut AsyncAsciiClient,
    config: &config::Config,
    delay: Duration,
    no_json: bool,
    poll_interval: Option<Duration>,
    format: Option<commandline::OutputFormat>,
    mode: Option<commandline::DaemonOutput>,
) -> Result<()> {
    let output = mode.unwrap_or(match config.output.mode {
        config::OutputMode::Console => commandline::DaemonOutput::Console,
        config::OutputMode::Mqtt => commandline::DaemonOutput::Mqtt,
    });
    let interval = delay.max(poll_interval.unwrap_or(config.daemon.poll_interval));
    let format = format.or_else(|| {
        (!(no_json && output == commandline::DaemonOutput::Console)).then_some(config.output.format)
    });
    daemon::run(
        client,
        output,
        interval,
        no_json,
        format,
        &config.mqtt,
        &config.daemon,
    )
    .await
}

async fn confirm_yes() -> Result<bool> {
    let mut input = String::new();
    BufReader::new(tokio::io::stdin())
        .read_line(&mut input)
        .await
        .context("Failed to read user confirmation")?;
    Ok(input.trim().eq_ignore_ascii_case("y"))
}

#[derive(Clone, Copy)]
struct RunSettings<'a> {
    config: &'a config::Config,
    timeout: Duration,
    delay: Duration,
    no_json: bool,
}

async fn run_serial(
    settings: RunSettings<'_>,
    device: &str,
    baud_rate: u32,
    address: u8,
    parity_and_stop_bit: commandline::ParityAndStopBit,
    command: Option<&commandline::Commands>,
) -> Result<()> {
    let delay = check_serial_delay(settings.delay, baud_rate);
    if let Some(commandline::Commands::Scan { max_address, force }) = command {
        return scan::handle_serial_scan(device, *max_address, *force, settings.timeout, delay)
            .await;
    }

    let (parity, stop_bits) = serial::parity_and_stop_bits_to_tokio(parity_and_stop_bit);
    let mut client = AsyncAsciiClient::connect_serial(
        device,
        baud_rate,
        parity,
        stop_bits,
        address,
        settings.timeout,
        delay,
    )?;
    handle_commands(
        &mut client,
        command,
        delay,
        settings.no_json,
        settings.config,
    )
    .await
}

async fn run_tcp(
    settings: RunSettings<'_>,
    address: &str,
    slave: u8,
    command: Option<&commandline::Commands>,
) -> Result<()> {
    trace!("Open TCP {address} slave {slave}");
    let mut client =
        AsyncAsciiClient::connect_tcp(address, slave, settings.timeout, settings.delay).await?;
    handle_commands(
        &mut client,
        command,
        settings.delay,
        settings.no_json,
        settings.config,
    )
    .await
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = commandline::Args::parse();
    let _log_handle =
        device_daemon_core::logging::init_flexi_logger(args.verbose.log_level_filter())?;
    if let Some(commandline::Connection::Service { action }) = args.connection.as_ref() {
        let (core_action, options) = action.as_core_parts();
        if matches!(core_action, CoreServiceAction::Install) {
            config::Config::load(&args.config)?;
        }
        return device_daemon_core::service_cli::manage_configured_service(
            core_action,
            "abl-evcc",
            options,
            &args.config,
            &[],
        );
    }
    let config = config::Config::load(&args.config)?;
    let timeout = args.timeout.unwrap_or(config.connection.timeout);
    let delay = args.delay.unwrap_or(config.connection.delay);
    let run_settings = RunSettings {
        config: &config,
        timeout,
        delay,
        no_json: args.no_json,
    };
    let serial = &config.connection.serial;
    let tcp = &config.connection.tcp;

    match args.connection.as_ref() {
        Some(commandline::Connection::Serial {
            device,
            baud_rate,
            address,
            parity_and_stop_bit,
            command,
        }) => {
            run_serial(
                run_settings,
                device.as_deref().unwrap_or(&serial.device),
                baud_rate.unwrap_or(serial.baud_rate),
                address.unwrap_or(serial.address),
                parity_and_stop_bit.unwrap_or(serial.parity_and_stop_bit),
                command.as_ref(),
            )
            .await?;
        }
        Some(commandline::Connection::Tcp {
            address,
            slave,
            command,
        }) => {
            run_tcp(
                run_settings,
                address.as_deref().unwrap_or(&tcp.address),
                slave.unwrap_or(tcp.slave),
                command.as_ref(),
            )
            .await?;
        }
        Some(commandline::Connection::Service { .. }) => unreachable!("service handled above"),
        None => match config.connection.mode {
            config::ConnectionMode::Serial => {
                run_serial(
                    run_settings,
                    &serial.device,
                    serial.baud_rate,
                    serial.address,
                    serial.parity_and_stop_bit,
                    None,
                )
                .await?;
            }
            config::ConnectionMode::Tcp => {
                run_tcp(run_settings, &tcp.address, tcp.slave, None).await?;
            }
        },
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_delay() {
        assert_eq!(minimum_serial_delay(1200).as_millis(), 32);
        assert_eq!(minimum_serial_delay(2400).as_millis(), 16);
        assert_eq!(minimum_serial_delay(4800).as_millis(), 8);
        assert_eq!(minimum_serial_delay(9600).as_millis(), 4);
        assert_eq!(minimum_serial_delay(19200).as_millis(), 2);
        assert_eq!(minimum_serial_delay(38400), Duration::from_micros(1_750));
        assert_eq!(minimum_serial_delay(57600), Duration::from_micros(1_750));

        // Fallback test
        let low_delay = Duration::from_millis(1);
        assert_eq!(
            check_serial_delay(low_delay, 9600),
            Duration::from_millis(4)
        );

        let good_delay = Duration::from_millis(50);
        assert_eq!(
            check_serial_delay(good_delay, 38400),
            Duration::from_millis(50)
        );
    }
}
