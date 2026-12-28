use crate::config::MqttSettings;
use abl_evcc_lib::{telemetry::DEVICE_TYPE, tokio_async::AsyncAsciiClient};
use anyhow::Result;
use device_daemon_core::{
    mqtt::{
        parse_mqtt_set_payload, process_daemon_command, MqttClient, MqttCommandResult,
        MqttControlMessage, MqttOutput,
    },
    CommandEffect, OutputFormat,
};
use std::time::Duration;
use tokio::sync::mpsc;

pub struct MqttSetup {
    pub output: MqttOutput,
    pub client: MqttClient,
    pub commands: Option<mpsc::Receiver<MqttControlMessage>>,
}

pub fn setup(config: &MqttSettings, format: OutputFormat) -> Result<MqttSetup> {
    let mut output_config = config.core.clone();
    output_config.allow_control |= config.allow_reset;
    let filter = format!("{}/command/#", output_config.topic);
    let mut output = MqttOutput::new(&output_config, DEVICE_TYPE, format, Some(filter), true)?;
    let client = output.client();
    let commands =
        if config.core.allow_control || config.allow_reset || config.core.allow_daemon_control {
            output.take_control_receiver()
        } else {
            None
        };
    Ok(MqttSetup {
        output,
        client,
        commands,
    })
}

pub async fn handle_command(
    config: &MqttSettings,
    mqtt: &MqttClient,
    wallbox: &mut AsyncAsciiClient,
    message: MqttControlMessage,
    connected: bool,
    poll_interval: &mut Duration,
) -> Result<CommandEffect> {
    let payload = String::from_utf8_lossy(&message.payload);
    log::info!(
        "Received MQTT command on topic '{}': '{}'",
        message.topic,
        payload
    );

    if let Some(command) = mqtt.command_name(&message.topic, "daemon") {
        return handle_daemon_control(config, mqtt, command, &message.payload, poll_interval).await;
    }

    if let Some(command) = mqtt.command_name(&message.topic, "device") {
        return handle_device_command(config, mqtt, wallbox, command, &message.payload, connected)
            .await;
    }

    publish_result(
        mqtt,
        None,
        "unknown",
        "rejected",
        None,
        Some("unsupported command topic".to_owned()),
    )
    .await;
    Ok(CommandEffect::Continue)
}

async fn handle_daemon_control(
    config: &MqttSettings,
    mqtt: &MqttClient,
    command: &str,
    payload: &[u8],
    poll_interval: &mut Duration,
) -> Result<CommandEffect> {
    let outcome = process_daemon_command(
        command,
        payload,
        config.core.allow_daemon_control,
        "daemon/",
        poll_interval,
    );
    if let Some(seconds) = outcome.poll_interval_secs {
        if let Err(error) = mqtt.publish_daemon_poll_interval(seconds).await {
            log::warn!("Failed to publish updated daemon poll interval: {error:#}");
        }
    }
    publish_result_message(mqtt, &outcome.result).await;
    Ok(outcome.effect)
}

async fn handle_device_command(
    config: &MqttSettings,
    mqtt: &MqttClient,
    wallbox: &mut AsyncAsciiClient,
    command: &str,
    payload: &[u8],
    connected: bool,
) -> Result<CommandEffect> {
    let (payload, request_id) = if matches!(
        command,
        "current" | "power" | "enable" | "wake_up" | "reset"
    ) {
        match parse_mqtt_set_payload(payload, "value") {
            Ok(request) => (request.value, request.request_id),
            Err(error) => {
                publish_result(
                    mqtt,
                    None,
                    &format!("device/{command}"),
                    "rejected",
                    None,
                    Some(format!(
                        "payload must be a scalar value or JSON with a `value` field: {error:#}"
                    )),
                )
                .await;
                return Ok(CommandEffect::Continue);
            }
        }
    } else {
        (String::from_utf8_lossy(payload).into_owned(), None)
    };

    if command == "reset" && !config.allow_reset {
        publish_rejected_device_command(
            mqtt,
            command,
            request_id.clone(),
            "reset command is disabled; set allow_reset: true to enable it",
        )
        .await;
        return Ok(CommandEffect::Continue);
    }
    if command != "reset" && !config.core.allow_control {
        publish_rejected_device_command(
            mqtt,
            command,
            request_id.clone(),
            "device control is disabled; set allow_control: true to enable it",
        )
        .await;
        return Ok(CommandEffect::Continue);
    }
    if !connected {
        publish_rejected_device_command(mqtt, command, request_id.clone(), "wallbox is offline")
            .await;
        return Ok(CommandEffect::Continue);
    }

    let mut reconnect = false;
    let mut rejected = false;
    let result: std::result::Result<(), String> = match command {
        "current" => {
            if let Ok(mut amps) = payload.trim().parse::<f32>() {
                if amps > 0.0 && amps > config.max_current {
                    log::warn!(
                        "Requested current {:.1}A exceeds MQTT max_current {:.1}A; capping",
                        amps,
                        config.max_current
                    );
                    amps = config.max_current;
                }
                if amps == 0.0 || (6.0..=80.0).contains(&amps) {
                    wallbox.set_current(amps).await.map_err(|error| {
                        reconnect = true;
                        error.to_string()
                    })
                } else {
                    rejected = true;
                    Err(format!(
                        "current {amps:.1}A is outside EVCC2 range (0 or 6..=80A)"
                    ))
                }
            } else {
                rejected = true;
                Err(format!("invalid current payload: {payload}"))
            }
        }
        "power" => {
            if let Ok(watts) = payload.trim().parse::<u32>() {
                let mut amps = abl_evcc_lib::protocol::power_watts_to_amperes(watts);
                if amps > 0.0 && amps > config.max_current {
                    log::warn!(
                        "Requested power {watts}W exceeds MQTT max_current {:.1}A; capping",
                        config.max_current
                    );
                    amps = config.max_current;
                }
                if amps == 0.0 || (6.0..=80.0).contains(&amps) {
                    wallbox.set_current(amps).await.map_err(|error| {
                        reconnect = true;
                        error.to_string()
                    })
                } else {
                    rejected = true;
                    Err(format!(
                        "power {watts}W converts to out-of-range current {amps:.1}A"
                    ))
                }
            } else {
                rejected = true;
                Err(format!("invalid power payload: {payload}"))
            }
        }
        "enable" => match payload.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "on" => {
                if (6.0..=80.0).contains(&config.max_current) {
                    wallbox
                        .enable(Some(config.max_current))
                        .await
                        .map_err(|error| {
                            reconnect = true;
                            error.to_string()
                        })
                } else {
                    rejected = true;
                    Err(format!(
                        "max_current {:.1}A is below the minimum 6A required to enable charging",
                        config.max_current
                    ))
                }
            }
            "false" | "0" | "off" => wallbox.disable().await.map_err(|error| {
                reconnect = true;
                error.to_string()
            }),
            _ => {
                rejected = true;
                Err(format!("invalid enable payload: {payload}"))
            }
        },
        "wake_up" => {
            if matches!(payload.trim().to_ascii_lowercase().as_str(), "true" | "1") {
                wallbox.wake_up().await.map_err(|error| {
                    reconnect = true;
                    error.to_string()
                })
            } else {
                rejected = true;
                Err(format!("invalid wake_up payload: {payload}"))
            }
        }
        "reset" => {
            if matches!(payload.trim().to_ascii_lowercase().as_str(), "true" | "1") {
                wallbox.reset().await.map_err(|error| {
                    reconnect = true;
                    error.to_string()
                })
            } else {
                rejected = true;
                Err(format!("invalid reset payload: {payload}"))
            }
        }
        other => {
            rejected = true;
            Err(format!("unknown device command: {other}"))
        }
    };

    let (status, error) = match result {
        Ok(()) => ("applied", None),
        Err(error) if rejected => ("rejected", Some(error)),
        Err(error) => {
            log::error!("Failed to execute MQTT command '{command}': {error}");
            ("failed", Some(error))
        }
    };
    publish_result(
        mqtt,
        request_id,
        &format!("device/{command}"),
        status,
        None,
        error,
    )
    .await;
    Ok(if reconnect {
        CommandEffect::Reconnect
    } else {
        CommandEffect::Continue
    })
}

async fn publish_rejected_device_command(
    mqtt: &MqttClient,
    command: &str,
    request_id: Option<String>,
    reason: &str,
) {
    publish_result(
        mqtt,
        request_id,
        &format!("device/{command}"),
        "rejected",
        None,
        Some(reason.to_owned()),
    )
    .await;
}

async fn publish_result(
    mqtt: &MqttClient,
    request_id: Option<String>,
    command: &str,
    status: &str,
    poll_interval_secs: Option<u64>,
    error: Option<String>,
) {
    publish_result_message(
        mqtt,
        &MqttCommandResult {
            request_id,
            command: command.to_owned(),
            status: status.to_owned(),
            poll_interval_secs,
            error,
        },
    )
    .await
}

async fn publish_result_message(mqtt: &MqttClient, result: &MqttCommandResult) {
    if let Err(error) = mqtt.publish_command_result(result).await {
        log::warn!("Failed to publish MQTT command result: {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MqttSettings;

    #[test]
    fn shared_mqtt_config_defaults_are_safe_with_wallbox_controls() {
        let config: MqttSettings = yaml_serde::from_str("topic: test/wallbox").unwrap();
        assert_eq!(config.core.host, "localhost");
        assert_eq!(config.core.port, 1883);
        assert_eq!(config.core.topic, "test/wallbox");
        assert!(!config.core.allow_control);
        assert!(!config.core.allow_daemon_control);
        assert!(!config.allow_reset);
        assert_eq!(config.max_current, 1.0);
        assert_eq!(config.core.keep_alive, Duration::from_secs(30));
        assert!(config.core.validate().is_ok());
    }

    #[test]
    fn shared_mqtt_config_parses_duration_and_legacy_keep_alive_key() {
        let config: MqttSettings = yaml_serde::from_str("keep_alive: 45s").unwrap();
        assert_eq!(config.core.keep_alive, Duration::from_secs(45));

        let legacy: MqttSettings = yaml_serde::from_str("keep_alive_secs: 30").unwrap();
        assert_eq!(legacy.core.keep_alive, Duration::from_secs(30));
    }

    #[test]
    fn reset_permission_alone_does_not_enable_generic_control() {
        let config: MqttSettings =
            yaml_serde::from_str("allow_control: false\nallow_reset: true").unwrap();
        assert!(!config.core.allow_control);
        assert!(config.allow_reset);
    }

    #[test]
    fn flattened_device_fields_and_shared_config_fields_parse_together() {
        let config: MqttSettings = yaml_serde::from_str(
            "allow_control: true\nallow_reset: true\nmax_current: 16.0\nqos: 1",
        )
        .unwrap();
        assert!(config.core.allow_control);
        assert!(config.allow_reset);
        assert_eq!(config.max_current, 16.0);
        assert_eq!(config.core.qos, 1);
    }
}
