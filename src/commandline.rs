use abl_evcc_lib::protocol::Address;
use clap::{Parser, Subcommand, ValueEnum};
use clap_verbosity_flag::{InfoLevel, Verbosity};
pub use device_daemon_core::duration::parse_duration;
pub use device_daemon_core::{service_cli::ServiceAction, OutputFormat};
use std::{path::PathBuf, time::Duration};

pub fn parse_address(s: &str) -> Result<u8, String> {
    let val = if s.starts_with("0x") || s.starts_with("0X") {
        u8::from_str_radix(&s[2..], 16).map_err(|e| format!("{e}"))?
    } else {
        s.parse::<u8>().map_err(|e| format!("{e}"))?
    };
    if val == Address::BROADCAST || (Address::MIN_MODBUS..=Address::MAX_MODBUS).contains(&val) {
        Ok(val)
    } else {
        Err(format!(
            "Address must be in range 0..={}, got {val}",
            Address::MAX_MODBUS
        ))
    }
}

pub fn parse_current(s: &str) -> Result<f32, String> {
    let val = s.parse::<f32>().map_err(|e| format!("{e}"))?;
    if val == 0.0 || (6.0..=80.0).contains(&val) {
        Ok(val)
    } else {
        Err(format!(
            "Current must be 0 (stop) or between 6A and 80A, got {val}"
        ))
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Default, serde::Deserialize)]
pub enum ParityAndStopBit {
    #[value(
        name = "8e1",
        alias = "8E1",
        help = "even parity, one stop bit (default for ABL eMH1 8E1)"
    )]
    #[serde(rename = "8e1", alias = "8E1")]
    #[default]
    EvenParityOneStopBit,
    #[value(name = "8n1", alias = "8N1", help = "no parity, one stop bit (8N1)")]
    #[serde(rename = "8n1", alias = "8N1")]
    NoParityOneStopBit,
    #[value(name = "8o1", alias = "8O1", help = "odd parity, one stop bit (8O1)")]
    #[serde(rename = "8o1", alias = "8O1")]
    OddParityOneStopBit,
    #[value(name = "8n2", alias = "8N2", help = "no parity, two stop bits (8N2)")]
    #[serde(rename = "8n2", alias = "8N2")]
    NoParityTwoStopBits,
}

impl ParityAndStopBit {
    pub const ALL: [Self; 4] = [
        Self::EvenParityOneStopBit,
        Self::NoParityOneStopBit,
        Self::OddParityOneStopBit,
        Self::NoParityTwoStopBits,
    ];
}

#[derive(Subcommand, Debug, Clone, PartialEq)]
pub enum Connection {
    /// Connect via local or virtual serial device (Modbus ASCII over RS485)
    Serial {
        /// Serial device path (e.g. /dev/ttyUSB0, COM1)
        #[arg(short, long)]
        device: Option<String>,

        /// Baud rate (default: 38400 for ABL eMH1)
        #[arg(long)]
        baud_rate: Option<u32>,

        /// Modbus slave address (1 to 247, or 0 for broadcast)
        #[arg(long, value_parser = parse_address)]
        address: Option<u8>,

        /// Parity and stop bits (default: 8e1)
        #[arg(long)]
        parity_and_stop_bit: Option<ParityAndStopBit>,

        #[command(subcommand)]
        command: Option<Commands>,
    },
    /// Connect via direct TCP to transparent serial server (e.g. Elfin EW11 at 192.168.3.128:8899)
    Tcp {
        /// TCP server address (e.g. 192.168.3.128:8899)
        address: Option<String>,

        /// Modbus slave address (1 to 247, or 0 for broadcast)
        #[arg(short, long, value_parser = parse_address)]
        slave: Option<u8>,

        #[command(subcommand)]
        command: Option<Commands>,
    },
    /// Manage an operating-system service for this configuration.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Subcommand, Debug, Clone, PartialEq)]
pub enum DaemonOutput {
    /// Continuously read and print values to the standard output (console).
    Console,
    /// Continuously read and publish values to an MQTT Broker
    Mqtt,
}

#[derive(Subcommand, Debug, Clone, PartialEq)]
pub enum Commands {
    /// Daemon mode to read all values continuously
    Daemon {
        /// Interval for repeated polling of values
        #[arg(value_parser = parse_duration, short, long)]
        poll_interval: Option<Duration>,
        /// Output as a JSON document or as individual values/topics.
        #[arg(long, value_enum)]
        format: Option<OutputFormat>,

        #[command(subcommand)]
        mode: Option<DaemonOutput>,
    },
    /// Scan the bus for connected ABL eMH1 wallbox (checks default 1, broadcast 0, then range)
    Scan {
        /// Maximum Modbus slave address to scan (default: 31, max: 247)
        #[arg(long, default_value = "31")]
        max_address: u8,

        /// Skip confirmation prompt
        #[arg(short, long)]
        force: bool,
    },
    /// Read all status, measurements, currents, and firmware info
    ReadAll,
    /// Read vehicle charging status (Register 0x0004 or 0x002E)
    ReadStatus,
    /// Read configured charging current limit / duty cycle (Register 0x0014)
    ReadCurrent,
    /// Set maximum charging current in Amperes per phase (0 to halt/disable, 6 to 80)
    SetCurrent {
        /// Current in Amperes per phase (0 to disable/stop, or 6 to 80)
        #[arg(value_parser = parse_current)]
        amperes: f32,

        /// Skip confirmation when setting 0A (stopping charging)
        #[arg(short, long)]
        force: bool,
    },
    /// Set maximum charging power in Watts total for 3 phases (converts to Amperes per phase at 3x230V)
    SetPower {
        /// Total 3-phase charging power in Watts (e.g. 11000 for 11kW = 16A, 0 to stop)
        watts: u32,

        /// Skip confirmation when setting 0W (stopping charging)
        #[arg(short, long)]
        force: bool,
    },
    /// Read 3-phase currents and active power (Register 0x002E)
    ReadCurrents,
    /// Read firmware revision and hardware configuration (Register 0x0001)
    ReadFirmware,
    /// Read wallbox system flags and diagnostic indicators (Register 0x0006)
    ReadSystemFlags,
    /// Read wallbox Modbus communication settings (Register 0x0003)
    ReadModbusSettings,
    /// Enable charging permission (sets charging current)
    Enable {
        /// Charging current in Amperes per phase (default: 16A)
        #[arg(default_value = "16", value_parser = parse_current)]
        amperes: f32,

        /// Optional total 3-phase charging power in Watts (overrides amperes if specified)
        #[arg(long)]
        power: Option<u32>,
    },
    /// Disable / revoke charging permission (halts charging)
    Disable {
        /// Skip confirmation when disabling charging
        #[arg(short, long)]
        force: bool,
    },
    /// Wake up sleeping vehicle via state E0 -> A1 Control Pilot sequence
    WakeUp,
    /// Reset the wallbox charge controller (Register 0x0005, code 0x5A5A)
    Reset {
        /// Skip confirmation when resetting the charge controller
        #[arg(short, long)]
        force: bool,
    },
}

const fn about_text() -> &'static str {
    "ABL eMH1 / eMH2 (EVCC2/3) wallbox Modbus ASCII tool"
}

#[derive(Parser, Debug)]
#[command(version, about = about_text(), long_about = None)]
pub struct Args {
    /// Path to the combined YAML configuration file.
    #[arg(short, long, global = true, default_value = "config.yml")]
    pub config: PathBuf,

    #[command(flatten)]
    pub verbose: Verbosity<InfoLevel>,

    /// Output to stdout not in JSON format
    #[arg(long, default_value = "false", global = true)]
    pub no_json: bool,

    /// Optional connection and operation override; omitted values use config.yml.
    #[command(subcommand)]
    pub connection: Option<Connection>,

    /// Modbus operations timeout
    #[arg(value_parser = parse_duration, long, global = true)]
    pub timeout: Option<Duration>,

    /// Delay between retry operations
    #[arg(value_parser = parse_duration, long, global = true)]
    pub delay: Option<Duration>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use device_daemon_core::service::{
        ServiceAction as CoreServiceAction, ServiceScope as CoreServiceScope,
    };
    use device_daemon_core::service_cli::{ServiceOptions, ServiceScope};

    #[test]
    fn test_parse_duration_human_units_and_compounds() {
        assert_eq!(parse_duration("5sec").unwrap(), Duration::from_secs(5));
        assert_eq!(
            parse_duration("2s 500ms").unwrap(),
            Duration::from_millis(2500)
        );
        assert_eq!(parse_duration("2h30m").unwrap(), Duration::from_secs(9000));
        assert_eq!(
            parse_duration("1month").unwrap(),
            Duration::from_secs(2_630_016)
        );
        assert_eq!(
            parse_duration("1year").unwrap(),
            Duration::from_secs(31_557_600)
        );
    }

    #[test]
    fn test_parse_current() {
        assert_eq!(parse_current("0").unwrap(), 0.0);
        assert_eq!(parse_current("0.0").unwrap(), 0.0);
        assert_eq!(parse_current("6").unwrap(), 6.0);
        assert_eq!(parse_current("6.0").unwrap(), 6.0);
        assert_eq!(parse_current("6.4").unwrap(), 6.4);
        assert_eq!(parse_current("7.5").unwrap(), 7.5);
        assert_eq!(parse_current("16").unwrap(), 16.0);
        assert_eq!(parse_current("16.5").unwrap(), 16.5);
        assert_eq!(parse_current("80").unwrap(), 80.0);
        assert_eq!(parse_current("80.0").unwrap(), 80.0);

        assert!(parse_current("5.9").is_err());
        assert!(parse_current("80.1").is_err());
        assert!(parse_current("-1").is_err());
        assert!(parse_current("invalid").is_err());
    }

    #[test]
    fn config_file_can_supply_the_connection_and_default_daemon() {
        let args = Args::try_parse_from(["abl-evcc", "--config", "wallbox.yml"]).unwrap();
        assert_eq!(args.config, PathBuf::from("wallbox.yml"));
        assert!(args.connection.is_none());
    }

    #[test]
    fn cli_connection_and_daemon_options_are_overrides() {
        let args = Args::try_parse_from([
            "abl-evcc",
            "tcp",
            "192.0.2.10:8899",
            "daemon",
            "--poll-interval",
            "2s",
            "--format",
            "individual",
            "mqtt",
        ])
        .unwrap();
        let Some(Connection::Tcp {
            address,
            command:
                Some(Commands::Daemon {
                    poll_interval,
                    format,
                    mode: Some(DaemonOutput::Mqtt),
                }),
            ..
        }) = args.connection
        else {
            panic!("expected TCP MQTT daemon command");
        };
        assert_eq!(address.as_deref(), Some("192.0.2.10:8899"));
        assert_eq!(poll_interval, Some(Duration::from_secs(2)));
        assert_eq!(format, Some(OutputFormat::Individual));
    }

    #[test]
    fn service_status_defaults_to_system_scope_without_a_name() {
        let args = Args::try_parse_from(["abl-evcc", "service", "status"]).unwrap();
        let Some(Connection::Service {
            action: ServiceAction::Status(options),
        }) = args.connection
        else {
            panic!("expected service status command");
        };
        assert_eq!(options.scope, ServiceScope::System);
        assert_eq!(options.name, None);
    }

    #[test]
    fn service_actions_and_scopes_map_to_core_types() {
        let options = ServiceOptions {
            name: Some("wallbox".to_owned()),
            scope: ServiceScope::User,
            run_as: None,
        };
        let cli_action = ServiceAction::Install(options.clone());
        let (action, mapped_options) = cli_action.as_core_parts();
        assert_eq!(action, CoreServiceAction::Install);
        assert_eq!(mapped_options, &options);
        assert_eq!(ServiceScope::User.into_core_scope(), CoreServiceScope::User);
        assert_eq!(
            ServiceScope::System.into_core_scope(),
            CoreServiceScope::System
        );
    }

    #[test]
    fn service_install_accepts_user_scope_and_name() {
        let args = Args::try_parse_from([
            "abl-evcc",
            "--config",
            "/etc/abl-evcc/keller.yml",
            "service",
            "install",
            "--name",
            "abl-evcc-keller",
            "--scope",
            "user",
        ])
        .unwrap();
        let Some(Connection::Service {
            action: ServiceAction::Install(options),
        }) = args.connection
        else {
            panic!("expected service install command");
        };
        assert_eq!(options.scope, ServiceScope::User);
        assert_eq!(options.name.as_deref(), Some("abl-evcc-keller"));
    }
}
