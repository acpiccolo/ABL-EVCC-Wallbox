use crate::{
    config::{DaemonConfig, MqttSettings},
    mqtt,
};
use abl_evcc_lib::{
    protocol::Evcc2Firmware, telemetry::AblEvccSnapshot, tokio_async::AsyncAsciiClient,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use device_daemon_core::{
    mqtt::{MqttClient, MqttControlMessage},
    CommandEffect, ConsoleOutput, DaemonConfig as CoreDaemonConfig, Device, EitherOutput,
    OutputFormat, OutputMode,
};
use std::time::Duration;

struct WallboxDevice<'a> {
    client: &'a mut AsyncAsciiClient,
    mqtt_client: Option<MqttClient>,
    mqtt_config: &'a MqttSettings,
    poll_interval: Duration,
    firmware: Option<Evcc2Firmware>,
    has_connected: bool,
}

#[async_trait]
impl Device<MqttControlMessage> for WallboxDevice<'_> {
    type Snapshot = AblEvccSnapshot;

    async fn connect(&mut self) -> Result<()> {
        if self.has_connected {
            self.client
                .reconnect()
                .await
                .context("Failed to reconnect to EVCC2 wallbox")?;
        }
        self.has_connected = true;
        self.firmware = self.client.read_firmware().await.ok();
        if let Some(mqtt) = &self.mqtt_client {
            if let Err(error) = mqtt
                .publish_daemon_poll_interval(self.poll_interval.as_secs())
                .await
            {
                log::warn!("Failed to publish daemon poll interval: {error:#}");
            }
        }
        Ok(())
    }

    async fn poll(&mut self) -> Result<AblEvccSnapshot> {
        let measurements = self
            .client
            .read_measurements()
            .await
            .context("Failed to read EVCC2 measurements")?;
        Ok(AblEvccSnapshot {
            measurements,
            firmware: self.firmware.map(Into::into),
        })
    }

    async fn handle_command(
        &mut self,
        command: MqttControlMessage,
        connected: bool,
    ) -> Result<CommandEffect> {
        let Some(mqtt_client) = &self.mqtt_client else {
            return Ok(CommandEffect::Continue);
        };
        mqtt::handle_command(
            self.mqtt_config,
            mqtt_client,
            self.client,
            command,
            connected,
            &mut self.poll_interval,
        )
        .await
    }

    fn poll_interval(&self) -> Option<Duration> {
        Some(self.poll_interval)
    }
}

pub async fn run(
    client: &mut AsyncAsciiClient,
    output_mode: OutputMode,
    interval: Duration,
    output_format: OutputFormat,
    mqtt_config: &MqttSettings,
    daemon_config: &DaemonConfig,
) -> Result<()> {
    let interval = if interval.is_zero() {
        daemon_config.poll_interval
    } else {
        interval
    };

    let (output, mqtt_client, control_receiver) = match output_mode {
        OutputMode::Console => (
            EitherOutput::First(ConsoleOutput::new(output_format)),
            None,
            None,
        ),
        OutputMode::Mqtt => {
            let setup = mqtt::setup(mqtt_config, output_format)?;
            (
                EitherOutput::Second(setup.output),
                Some(setup.client),
                setup.commands,
            )
        }
    };

    let device = WallboxDevice {
        client,
        mqtt_client,
        mqtt_config,
        poll_interval: interval,
        firmware: None,
        has_connected: false,
    };

    device_daemon_core::run(
        device,
        output,
        control_receiver,
        CoreDaemonConfig {
            poll_interval: interval,
            ..CoreDaemonConfig::default()
        },
    )
    .await
    .context("Shared device daemon stopped with an error")
}
