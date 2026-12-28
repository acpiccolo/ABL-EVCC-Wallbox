use crate::commandline::ParityAndStopBit;
use anyhow::{bail, Context, Result};
pub use device_daemon_core::config::{
    ConnectionMode, DaemonConfig, OutputConfig, ResolvedConnection as CoreResolvedConnection,
    TcpConfig,
};
use device_daemon_core::{
    config::{
        load_yaml_config, resolve_connection, validate_modbus_address, ConnectionOverrides,
        SerialDefaults,
    },
    duration::deserialize_duration,
    MqttConfig,
};
pub use device_daemon_core::{validate_poll_interval, OutputMode};
use serde::Deserialize;
use std::{path::Path, time::Duration};

pub const DEFAULT_CONFIG_FILE: &str = "config.yml";

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub connection: ConnectionConfig,
    pub daemon: DaemonConfig,
    pub output: OutputConfig,
    pub mqtt: MqttSettings,
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let mut config: Self = load_yaml_config(path)?;
        config.mqtt.core.apply_env_overrides()?;
        config.mqtt.apply_device_env_overrides()?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
        self.connection.validate()?;
        validate_poll_interval(self.daemon.poll_interval, "daemon.poll_interval")?;
        self.mqtt.core.validate()?;
        self.mqtt.validate_device_settings()
    }

    pub fn resolve_connection(
        &self,
        cli_connection: Option<crate::commandline::Connection>,
    ) -> Result<(ResolvedConnection, Option<crate::commandline::Commands>)> {
        use crate::commandline::Connection;

        let serial = SerialDefaults {
            device: &self.connection.serial.device,
            baud_rate: u16::try_from(self.connection.serial.baud_rate)
                .context("connection.serial.baud_rate must fit in u16")?,
            address: self.connection.serial.address,
        };
        let default_framing = self.connection.serial.parity_and_stop_bit;

        match cli_connection {
            Some(Connection::Tcp {
                address,
                slave,
                command,
            }) => {
                let overrides = ConnectionOverrides::from_tcp(address.as_deref(), slave);
                let resolved = resolve_connection(
                    ConnectionMode::Tcp,
                    &self.connection.tcp,
                    serial,
                    overrides,
                    default_framing,
                    Ok,
                    |baud_rate| Ok(u32::from(baud_rate)),
                )?;
                Ok((resolved, command))
            }
            Some(Connection::Serial {
                device,
                baud_rate,
                address,
                parity_and_stop_bit,
                command,
            }) => {
                let baud_override = baud_rate
                    .map(|value| {
                        u16::try_from(value).context("connection.serial.baud_rate must fit in u16")
                    })
                    .transpose()?;
                let overrides =
                    ConnectionOverrides::from_serial(device.as_deref(), baud_override, address);
                let framing = parity_and_stop_bit.unwrap_or(default_framing);
                let resolved = resolve_connection(
                    ConnectionMode::Serial,
                    &self.connection.tcp,
                    serial,
                    overrides,
                    framing,
                    Ok,
                    |baud_rate| Ok(u32::from(baud_rate)),
                )?;
                Ok((resolved, command))
            }
            Some(Connection::Service { .. }) => {
                bail!("Service commands do not open a Modbus connection")
            }
            None => {
                let resolved = resolve_connection(
                    self.connection.mode,
                    &self.connection.tcp,
                    serial,
                    ConnectionOverrides::default(),
                    default_framing,
                    Ok,
                    |baud_rate| Ok(u32::from(baud_rate)),
                )?;
                Ok((resolved, None))
            }
        }
    }
}

pub type ResolvedConnection = CoreResolvedConnection<u8, u32, ParityAndStopBit>;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MqttSettings {
    #[serde(flatten)]
    pub core: MqttConfig,
    pub allow_reset: bool,
    pub max_current: f32,
}

impl Default for MqttSettings {
    fn default() -> Self {
        Self {
            core: MqttConfig::default(),
            allow_reset: false,
            max_current: 1.0,
        }
    }
}

impl MqttSettings {
    fn apply_device_env_overrides(&mut self) -> Result<()> {
        if let Ok(value) = std::env::var("MQTT_ALLOW_RESET") {
            self.allow_reset = value
                .parse::<bool>()
                .context("Invalid value for environment variable MQTT_ALLOW_RESET")?;
        }
        if let Ok(value) = std::env::var("MQTT_MAX_CURRENT") {
            self.max_current = value
                .parse::<f32>()
                .context("Invalid value for environment variable MQTT_MAX_CURRENT")?;
        }
        Ok(())
    }

    fn validate_device_settings(&self) -> Result<()> {
        if !self.max_current.is_finite() || self.max_current < 0.0 {
            bail!("MQTT max_current must be a finite, non-negative value");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConnectionConfig {
    pub mode: ConnectionMode,
    #[serde(deserialize_with = "deserialize_duration")]
    pub timeout: Duration,
    #[serde(deserialize_with = "deserialize_duration")]
    pub delay: Duration,
    pub tcp: TcpConfig,
    pub serial: SerialConfig,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            mode: ConnectionMode::Serial,
            timeout: Duration::from_secs(3),
            delay: Duration::from_millis(100),
            tcp: TcpConfig {
                address: "127.0.0.1:8899".to_owned(),
                slave: 1,
            },
            serial: SerialConfig::default(),
        }
    }
}

impl ConnectionConfig {
    fn validate(&self) -> Result<()> {
        if self.timeout.is_zero() {
            bail!("connection.timeout must be greater than zero");
        }
        if self.tcp.address.trim().is_empty() {
            bail!("connection.tcp.address must not be empty");
        }
        validate_modbus_address(self.tcp.slave, true, "connection.tcp.slave")?;
        if self.serial.device.trim().is_empty() {
            bail!("connection.serial.device must not be empty");
        }
        if self.serial.baud_rate == 0 {
            bail!("connection.serial.baud_rate must be greater than zero");
        }
        validate_modbus_address(self.serial.address, true, "connection.serial.address")
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SerialConfig {
    pub device: String,
    pub baud_rate: u32,
    pub address: u8,
    pub parity_and_stop_bit: ParityAndStopBit,
}

impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            device: if cfg!(target_os = "windows") {
                "COM1".to_owned()
            } else {
                "/dev/ttyUSB0".to_owned()
            },
            baud_rate: 38_400,
            address: 1,
            parity_and_stop_bit: ParityAndStopBit::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use device_daemon_core::OutputFormat;

    #[test]
    fn parses_full_runtime_configuration() {
        let yaml = r#"
connection:
  mode: serial
  serial:
    device: /dev/ttyUSB1
    baud_rate: 19200
    address: 3
    parity_and_stop_bit: 8n1
daemon:
  poll_interval: 10s
output:
  mode: mqtt
  format: individual
mqtt:
  topic: wallbox/garage
  allow_daemon_control: true
"#;
        let config: Config = yaml_serde::from_str(yaml).unwrap();
        assert_eq!(config.connection.mode, ConnectionMode::Serial);
        assert_eq!(config.connection.serial.device, "/dev/ttyUSB1");
        assert_eq!(
            config.connection.serial.parity_and_stop_bit,
            ParityAndStopBit::NoParityOneStopBit
        );
        assert_eq!(config.daemon.poll_interval, Duration::from_secs(10));
        assert_eq!(config.output.mode, OutputMode::Mqtt);
        assert_eq!(config.output.format, OutputFormat::Individual);
        assert!(config.mqtt.core.allow_daemon_control);
    }

    #[test]
    fn rejects_invalid_connection_values() {
        let mut config = Config::default();
        config.connection.serial.address = 248;
        assert!(config.validate().is_err());
    }

    #[test]
    fn parses_human_readable_connection_and_daemon_durations() {
        let yaml = r#"
connection:
  timeout: 2500ms
  delay: 75ms
daemon:
  poll_interval: 2m30s
"#;
        let config: Config = yaml_serde::from_str(yaml).unwrap();
        assert_eq!(config.connection.timeout, Duration::from_millis(2500));
        assert_eq!(config.connection.delay, Duration::from_millis(75));
        assert_eq!(config.daemon.poll_interval, Duration::from_secs(150));
    }

    #[test]
    fn bundled_config_uses_human_readable_durations() {
        let config: Config = yaml_serde::from_str(include_str!("../config.yml")).unwrap();
        config.validate().unwrap();
        assert_eq!(config.connection.timeout, Duration::from_secs(3));
        assert_eq!(config.connection.delay, Duration::from_millis(100));
        assert_eq!(config.daemon.poll_interval, Duration::from_secs(5));
    }

    #[test]
    fn validates_daemon_poll_interval_bounds() {
        let mut config = Config::default();
        config.daemon.poll_interval = Duration::ZERO;
        assert!(config.validate().is_err());

        config.daemon.poll_interval =
            device_daemon_core::MAX_POLL_INTERVAL + Duration::from_secs(1);
        assert!(config.validate().is_err());
    }
}
