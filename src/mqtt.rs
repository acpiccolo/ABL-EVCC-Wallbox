use abl_evcc_lib::{protocol, tokio_async::AsyncAsciiClient};
use anyhow::{bail, Context, Result};
use rumqttc::{
    AsyncClient, Event, Incoming, LastWill, MqttOptions, PublishOptions, QoS, Transport,
};
use serde::Deserialize;
use std::{
    fmt,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, watch};

#[derive(Deserialize, Clone)]
pub struct MqttConfig {
    #[serde(default = "MqttConfig::default_host")]
    pub host: String,
    #[serde(default = "MqttConfig::default_port")]
    pub port: u16,
    #[serde(default)]
    pub tls: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(default = "MqttConfig::default_topic")]
    pub topic: String,
    #[serde(default = "MqttConfig::default_client_id")]
    pub client_id: String,
    #[serde(default = "MqttConfig::default_qos")]
    pub qos: u8,
    #[serde(default = "MqttConfig::default_keep_alive_secs")]
    pub keep_alive_secs: u16,
    #[serde(default)]
    pub allow_control: bool,
    #[serde(default)]
    pub allow_reset: bool,
    #[serde(default = "MqttConfig::default_max_current")]
    pub max_current: f32,
}

impl fmt::Debug for MqttConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MqttConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "********"))
            .field("topic", &self.topic)
            .field("client_id", &self.client_id)
            .field("qos", &self.qos)
            .field("keep_alive_secs", &self.keep_alive_secs)
            .field("allow_control", &self.allow_control)
            .field("allow_reset", &self.allow_reset)
            .field("max_current", &self.max_current)
            .finish()
    }
}

impl MqttConfig {
    fn default_host() -> String {
        "localhost".into()
    }

    fn default_port() -> u16 {
        1883
    }

    fn default_topic() -> String {
        "abl-evcc".into()
    }

    fn default_client_id() -> String {
        "abl-evcc".into()
    }

    fn default_qos() -> u8 {
        0
    }

    fn default_keep_alive_secs() -> u16 {
        30
    }

    fn default_max_current() -> f32 {
        1.0
    }

    pub const DEFAULT_CONFIG_FILE: &str = "mqtt.yaml";

    pub fn load(config_file_path: &str) -> Result<Self> {
        log::debug!("Loading config file from {:?}", config_file_path);
        let config_file = std::fs::File::open(config_file_path)
            .with_context(|| format!("Cannot open MQTT config file {:?}", config_file_path))?;
        let mut config: Self = yaml_serde::from_reader(&config_file).with_context(|| {
            format!("Cannot read MQTT config from file: {:?}", config_file_path)
        })?;

        macro_rules! env_override {
            ($name:literal, $field:ident, $type:ty) => {
                if let Ok(value) = std::env::var($name) {
                    config.$field = value.parse::<$type>().with_context(|| {
                        format!("Invalid value for environment variable {}", $name)
                    })?;
                }
            };
        }

        env_override!("MQTT_HOST", host, String);
        env_override!("MQTT_PORT", port, u16);
        env_override!("MQTT_TLS", tls, bool);
        env_override!("MQTT_TOPIC", topic, String);
        env_override!("MQTT_CLIENT_ID", client_id, String);
        env_override!("MQTT_QOS", qos, u8);
        env_override!("MQTT_KEEP_ALIVE_SECS", keep_alive_secs, u16);
        env_override!("MQTT_ALLOW_CONTROL", allow_control, bool);
        env_override!("MQTT_ALLOW_RESET", allow_reset, bool);
        env_override!("MQTT_MAX_CURRENT", max_current, f32);
        if let Ok(value) = std::env::var("MQTT_USERNAME") {
            config.username = Some(value);
        }
        if let Ok(value) = std::env::var("MQTT_PASSWORD") {
            config.password = Some(value);
        }

        if config.host.trim().is_empty() {
            bail!("MQTT host must not be empty");
        }
        if config.port == 0 {
            bail!("MQTT port must be greater than zero");
        }
        if config.topic.trim().is_empty()
            || config.topic.contains('+')
            || config.topic.contains('#')
        {
            bail!("MQTT topic must be non-empty and cannot contain wildcards");
        }
        if config.client_id.trim().is_empty() {
            bail!("MQTT client_id must not be empty");
        }
        if config.keep_alive_secs == 0 {
            bail!("MQTT keep_alive_secs must be greater than zero");
        }
        if config.username.is_none() && config.password.is_some() {
            bail!("MQTT password requires a username");
        }
        config.qos()?;
        if !config.max_current.is_finite() || config.max_current < 0.0 {
            bail!("MQTT max_current must be a finite, non-negative value");
        }
        Ok(config)
    }

    fn qos(&self) -> Result<QoS> {
        match self.qos {
            0 => Ok(QoS::AtMostOnce),
            1 => Ok(QoS::AtLeastOnce),
            2 => Ok(QoS::ExactlyOnce),
            other => bail!("MQTT QoS must be 0, 1, or 2, got {other}"),
        }
    }

    pub fn create_client(&self) -> Result<(AsyncClient, rumqttc::EventLoop)> {
        let mut options = MqttOptions::new(&self.client_id, (&self.host, self.port));
        options.set_keep_alive(self.keep_alive_secs);
        options.set_last_will(LastWill::new(
            format!("{}/availability", self.topic),
            "offline",
            QoS::AtLeastOnce,
            true,
        ));
        if self.username.is_some() || self.password.is_some() {
            options.set_credentials(
                self.username.clone().unwrap_or_default(),
                self.password
                    .as_deref()
                    .unwrap_or_default()
                    .as_bytes()
                    .to_vec(),
            );
        }
        if self.tls {
            options.set_transport(Transport::tls_with_default_config());
        }
        AsyncClient::builder(options)
            .capacity(32)
            .try_build()
            .context("Cannot create MQTT client")
    }
}

pub struct IncomingMessage {
    pub topic: String,
    pub payload: Vec<u8>,
}

pub struct MqttPublisher {
    client: AsyncClient,
    topic: String,
    availability_topic: String,
    qos: QoS,
    max_current: f32,
    allow_reset: bool,
    event_task: tokio::task::JoinHandle<()>,
}

impl MqttPublisher {
    pub async fn new(
        config_file: &str,
    ) -> Result<(
        Self,
        mpsc::Receiver<IncomingMessage>,
        watch::Receiver<Option<bool>>,
    )> {
        let config = MqttConfig::load(config_file)?;
        let qos = config.qos()?;
        let (client, mut eventloop) = config.create_client()?;
        let (sender, receiver) = mpsc::channel(32);
        let availability_topic = format!("{}/availability", config.topic);
        let (connection_sender, connection_receiver) = watch::channel(None);

        let event_task = tokio::spawn(async move {
            loop {
                match eventloop.poll().await {
                    Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                        connection_sender.send_replace(Some(true));
                    }
                    Ok(Event::Incoming(Incoming::Publish(publish))) => {
                        let message = IncomingMessage {
                            topic: String::from_utf8_lossy(&publish.topic).into_owned(),
                            payload: publish.payload.to_vec(),
                        };
                        if sender.send(message).await.is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        connection_sender.send_replace(Some(false));
                        log::warn!("MQTT connection error: {error}; reconnecting");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        });

        log::info!(
            "Connecting to MQTT broker {}:{} (TLS: {}, client_id: {})",
            config.host,
            config.port,
            config.tls,
            config.client_id
        );
        if config.allow_control {
            let sub_topic = format!("{}/set/#", config.topic);
            client
                .subscribe(&sub_topic, qos)
                .await
                .with_context(|| format!("Failed to subscribe to {sub_topic}"))?;
        } else if config.allow_reset {
            let sub_topic = format!("{}/set/reset", config.topic);
            client
                .subscribe(&sub_topic, qos)
                .await
                .with_context(|| format!("Failed to subscribe to {sub_topic}"))?;
        } else {
            log::info!("MQTT remote control and reset are disabled (read-only mode).");
        }

        Ok((
            Self {
                client,
                topic: config.topic,
                availability_topic,
                qos,
                max_current: config.max_current,
                allow_reset: config.allow_reset,
                event_task,
            },
            receiver,
            connection_receiver,
        ))
    }

    pub async fn publish_mqtt_availability(&self, online: bool) -> Result<()> {
        let payload = if online { "online" } else { "offline" };
        tokio::time::timeout(
            Duration::from_secs(1),
            self.client.publish(
                self.availability_topic.clone(),
                payload,
                PublishOptions::new(QoS::AtLeastOnce).retained(),
            ),
        )
        .await
        .context("Timed out queuing MQTT daemon availability")?
        .context("Cannot publish MQTT daemon availability")
    }

    pub async fn publish_wallbox_availability(&self, available: Option<bool>) -> Result<()> {
        let payload = match available {
            Some(true) => "online",
            Some(false) => "offline",
            None => "unknown",
        };
        tokio::time::timeout(
            Duration::from_secs(1),
            self.client.publish(
                format!("{}/device/availability", self.topic),
                payload,
                PublishOptions::new(QoS::AtLeastOnce).retained(),
            ),
        )
        .await
        .context("Timed out queuing MQTT wallbox availability")?
        .context("Cannot publish MQTT wallbox availability")
    }

    pub async fn handle_message(
        &self,
        message: IncomingMessage,
        wallbox: &mut AsyncAsciiClient,
    ) -> bool {
        let payload = String::from_utf8_lossy(&message.payload);
        log::info!(
            "Received MQTT command on topic '{}': '{}'",
            message.topic,
            payload
        );

        let prefix = format!("{}/set/", self.topic);
        let Some(command) = message.topic.strip_prefix(&prefix) else {
            return false;
        };
        let result = match command {
            "current" => {
                if let Ok(mut amps) = payload.trim().parse::<f32>() {
                    if amps > 0.0 && amps > self.max_current {
                        log::warn!(
                            "Requested current {:.1}A exceeds MQTT max_current {:.1}A; capping",
                            amps,
                            self.max_current
                        );
                        amps = self.max_current;
                    }
                    if amps == 0.0 || (6.0..=80.0).contains(&amps) {
                        wallbox.set_current(amps).await
                    } else {
                        log::warn!("Current {:.1}A is outside EVCC2 range (0 or 6..=80A)", amps);
                        return false;
                    }
                } else {
                    log::warn!("Invalid MQTT current payload: {payload}");
                    return false;
                }
            }
            "power" => {
                if let Ok(watts) = payload.trim().parse::<u32>() {
                    let mut amps = protocol::power_watts_to_amperes(watts);
                    if amps > 0.0 && amps > self.max_current {
                        log::warn!(
                            "Requested power {watts}W exceeds MQTT max_current {:.1}A; capping",
                            self.max_current
                        );
                        amps = self.max_current;
                    }
                    if amps == 0.0 || (6.0..=80.0).contains(&amps) {
                        wallbox.set_current(amps).await
                    } else {
                        log::warn!(
                            "Power {watts}W converts to out-of-range current {:.1}A",
                            amps
                        );
                        return false;
                    }
                } else {
                    log::warn!("Invalid MQTT power payload: {payload}");
                    return false;
                }
            }
            "enable" => match payload.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "on" => {
                    if (6.0..=80.0).contains(&self.max_current) {
                        wallbox.enable(Some(self.max_current)).await
                    } else {
                        log::warn!(
                            "MQTT max_current {:.1}A is below the minimum 6A required to enable charging",
                            self.max_current
                        );
                        return false;
                    }
                }
                "false" | "0" | "off" => wallbox.disable().await,
                _ => {
                    log::warn!("Invalid MQTT enable payload: {payload}");
                    return false;
                }
            },
            "wake_up" => {
                if matches!(payload.trim().to_ascii_lowercase().as_str(), "true" | "1") {
                    wallbox.wake_up().await
                } else {
                    return false;
                }
            }
            "reset" => {
                if !self.allow_reset {
                    log::warn!(
                        "MQTT reset command is disabled; set allow_reset: true to enable it"
                    );
                    return false;
                }
                if matches!(payload.trim().to_ascii_lowercase().as_str(), "true" | "1") {
                    wallbox.reset().await
                } else {
                    return false;
                }
            }
            other => {
                log::warn!("Unknown MQTT command topic: {other}");
                return false;
            }
        };
        if let Err(error) = result {
            log::error!("Failed to execute MQTT command '{command}': {error}");
            return true;
        }
        false
    }

    pub async fn publish_measurements(
        &self,
        measurements: &protocol::Evcc2Measurements,
        firmware: Option<&protocol::Evcc2Firmware>,
    ) -> Result<()> {
        let mut values = serde_json::Map::new();
        values.insert(
            "measurements".into(),
            serde_json::to_value(measurements).context("Cannot serialize wallbox measurements")?,
        );
        if let Some(firmware) = firmware {
            values.insert(
                "firmware".into(),
                serde_json::to_value(firmware).context("Cannot serialize wallbox firmware")?,
            );
        }
        let payload = state_payload("abl_evcc", serde_json::Value::Object(values))?;
        self.client
            .publish(
                format!("{}/state", self.topic),
                payload,
                PublishOptions::new(self.qos).retained(),
            )
            .await
            .context("Cannot publish MQTT state")
    }

    pub async fn disconnect(self) {
        if let Err(error) = self.publish_mqtt_availability(false).await {
            log::warn!("Failed to publish MQTT daemon offline state: {error}");
        }
        match tokio::time::timeout(Duration::from_secs(1), self.client.disconnect()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => log::warn!("Failed to disconnect cleanly from MQTT broker: {error}"),
            Err(_) => log::warn!("Timed out while disconnecting from MQTT broker."),
        }
        self.event_task.abort();
    }
}

fn state_payload(device: &str, values: serde_json::Value) -> Result<String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("System clock is before the Unix epoch")?
        .as_millis() as u64;
    Ok(serde_json::json!({
        "schema_version": 1,
        "device": device,
        "timestamp_unix_ms": timestamp,
        "values": values,
    })
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_uses_rumqttc_defaults() {
        let config: MqttConfig = yaml_serde::from_str("topic: test/wallbox").unwrap();
        assert_eq!(config.host, "localhost");
        assert_eq!(config.port, 1883);
        assert!(!config.tls);
        assert_eq!(config.topic, "test/wallbox");
        assert_eq!(config.qos, 0);
        assert_eq!(config.keep_alive_secs, 30);
        assert!(!config.allow_control);
        assert!(!config.allow_reset);
        assert_eq!(config.max_current, 1.0);
        assert_eq!(config.qos().unwrap(), QoS::AtMostOnce);
    }

    #[test]
    fn config_allows_reset_independently_of_control() {
        let config: MqttConfig =
            yaml_serde::from_str("allow_control: false\nallow_reset: true").unwrap();
        assert!(!config.allow_control);
        assert!(config.allow_reset);
    }

    #[test]
    fn config_rejects_keep_alive_above_rumqttc_limit() {
        assert!(yaml_serde::from_str::<MqttConfig>("keep_alive_secs: 65536").is_err());
    }

    #[test]
    fn config_rejects_invalid_qos() {
        let config: MqttConfig = yaml_serde::from_str("qos: 3").unwrap();
        assert!(config.qos().is_err());
    }

    #[test]
    fn state_payload_uses_shared_envelope() {
        let payload = state_payload("abl_evcc", serde_json::json!({"status": "A"})).unwrap();
        let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["device"], "abl_evcc");
        assert!(value["timestamp_unix_ms"].is_u64());
        assert_eq!(value["values"]["status"], "A");
    }
}
