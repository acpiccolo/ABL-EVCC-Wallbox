use abl_evcc_lib::tokio_async::AsyncAsciiClient;
use anyhow::Result;
use log::{error, info, warn};
use std::time::Duration;

use crate::{commandline, mqtt};

enum DaemonEvent {
    Tick,
    Message(Option<mqtt::IncomingMessage>),
    MqttConnection(Result<Option<bool>, tokio::sync::watch::error::RecvError>),
    Reconnect,
    Shutdown(std::io::Result<()>),
}

async fn update_wallbox_availability(
    publisher: Option<&mqtt::MqttPublisher>,
    previous: &mut Option<bool>,
    available: bool,
) {
    if *previous == Some(available) {
        return;
    }
    *previous = Some(available);

    if let Some(publisher) = publisher {
        if let Err(error) = publisher
            .publish_wallbox_availability(Some(available))
            .await
        {
            error!("Failed to publish wallbox availability: {error}");
        }
    }
}

pub async fn run(
    client: &mut AsyncAsciiClient,
    output: commandline::DaemonOutput,
    interval: Duration,
    no_json: bool,
) -> Result<()> {
    anyhow::ensure!(
        !interval.is_zero(),
        "Polling interval must be greater than zero"
    );
    let (mqtt_publisher, mut incoming, mut mqtt_connection) = match &output {
        commandline::DaemonOutput::Mqtt { mqtt_config } => {
            let (publisher, receiver, connection) = mqtt::MqttPublisher::new(mqtt_config).await?;
            (Some(publisher), Some(receiver), Some(connection))
        }
        commandline::DaemonOutput::Console => (None, None, None),
    };

    let mut wallbox_available = None;
    if let Some(publisher) = &mqtt_publisher {
        if let Err(error) = publisher.publish_wallbox_availability(None).await {
            error!("Failed to publish initial wallbox availability: {error}");
        }
    }

    let mut firmware = client.read_firmware().await.ok();
    let mut poll_interval = tokio::time::interval(interval);
    poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut reconnect_at = None;
    let mut reconnect_delay = Duration::from_secs(1);
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);

    loop {
        let event = tokio::select! {
            _ = poll_interval.tick(), if reconnect_at.is_none() => DaemonEvent::Tick,
            _ = tokio::time::sleep_until(
                reconnect_at.unwrap_or_else(tokio::time::Instant::now)
            ), if reconnect_at.is_some() => DaemonEvent::Reconnect,
            message = async {
                incoming
                    .as_mut()
                    .expect("message branch is enabled only with an MQTT receiver")
                    .recv()
                    .await
            }, if incoming.is_some() && reconnect_at.is_none() => DaemonEvent::Message(message),
            connection = async {
                let receiver = mqtt_connection
                    .as_mut()
                    .expect("MQTT connection branch requires a receiver");
                receiver
                    .changed()
                    .await
                    .map(|()| *receiver.borrow_and_update())
            }, if mqtt_connection.is_some() => DaemonEvent::MqttConnection(connection),
            result = &mut shutdown => DaemonEvent::Shutdown(result),
        };

        match event {
            DaemonEvent::Tick => match client.read_measurements().await {
                Ok(measurements) => {
                    update_wallbox_availability(
                        mqtt_publisher.as_ref(),
                        &mut wallbox_available,
                        true,
                    )
                    .await;
                    match &output {
                        commandline::DaemonOutput::Console => {
                            if no_json {
                                println!("{measurements}");
                            } else {
                                match serde_json::to_string_pretty(&measurements) {
                                    Ok(json) => println!("{json}"),
                                    Err(error) => {
                                        error!("Failed to serialize measurements: {error}")
                                    }
                                }
                            }
                        }
                        commandline::DaemonOutput::Mqtt { .. } => {
                            if let Some(publisher) = &mqtt_publisher {
                                if let Err(error) = publisher
                                    .publish_measurements(&measurements, firmware.as_ref())
                                    .await
                                {
                                    error!("Failed to publish measurements to MQTT: {error}");
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    error!("Error reading measurements from EVCC2/3 device: {error}");
                    warn!("Scheduling wallbox reconnect in {reconnect_delay:?}");
                    reconnect_at = Some(tokio::time::Instant::now() + reconnect_delay);
                    update_wallbox_availability(
                        mqtt_publisher.as_ref(),
                        &mut wallbox_available,
                        false,
                    )
                    .await;
                }
            },
            DaemonEvent::Message(Some(message)) => {
                if let Some(publisher) = &mqtt_publisher {
                    if publisher.handle_message(message, client).await {
                        warn!(
                            "Wallbox command failed; scheduling a reconnect in {reconnect_delay:?}"
                        );
                        reconnect_at = Some(tokio::time::Instant::now() + reconnect_delay);
                        update_wallbox_availability(Some(publisher), &mut wallbox_available, false)
                            .await;
                    }
                }
            }
            DaemonEvent::Message(None) => {
                warn!("MQTT control message channel closed; continuing without messages.");
                incoming = None;
            }
            DaemonEvent::MqttConnection(Ok(Some(true))) => {
                if let Some(publisher) = &mqtt_publisher {
                    if let Err(error) = publisher.publish_mqtt_availability(true).await {
                        error!("Failed to publish MQTT daemon online state: {error}");
                    }
                    if let Err(error) = publisher
                        .publish_wallbox_availability(wallbox_available)
                        .await
                    {
                        error!("Failed to publish wallbox availability: {error}");
                    }
                }
            }
            DaemonEvent::MqttConnection(Ok(Some(false))) => {
                info!("MQTT connection lost; broker will mark daemon offline.");
            }
            DaemonEvent::MqttConnection(Ok(None)) => {}
            DaemonEvent::MqttConnection(Err(_)) => {
                warn!("MQTT connection status channel closed.");
                mqtt_connection = None;
            }
            DaemonEvent::Reconnect => match client.reconnect().await {
                Ok(()) => {
                    info!("Wallbox connection re-established.");
                    firmware = client.read_firmware().await.ok();
                    reconnect_at = None;
                    reconnect_delay = Duration::from_secs(1);
                }
                Err(error) => {
                    error!("Failed to reconnect to wallbox: {error}");
                    reconnect_at = Some(tokio::time::Instant::now() + reconnect_delay);
                    reconnect_delay = (reconnect_delay * 2).min(Duration::from_secs(30));
                }
            },
            DaemonEvent::Shutdown(Ok(())) => {
                info!("Received shutdown signal. Stopping daemon gracefully...");
                break;
            }
            DaemonEvent::Shutdown(Err(error)) => {
                warn!("Failed to listen for Ctrl-C: {error}");
                break;
            }
        }
    }

    if let Some(publisher) = mqtt_publisher {
        publisher.disconnect().await;
    }

    info!("Modbus ASCII Daemon stopped cleanly.");
    Ok(())
}
