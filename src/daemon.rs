use crate::{
    commandline::{DaemonOutput, OutputFormat},
    config::{DaemonConfig, MqttSettings},
    mqtt,
};
use abl_evcc_lib::{
    protocol::Evcc2Firmware,
    telemetry::{AblEvccSnapshot, DEVICE_TYPE},
    tokio_async::AsyncAsciiClient,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use device_daemon_core::{
    mqtt::{MqttClient, MqttControlMessage, MqttOutput},
    CommandEffect, ConsoleOutput, DaemonConfig as CoreDaemonConfig, Device, EitherOutput,
    HardwareStatus, Output as CoreOutput,
};
use std::time::Duration;

enum WallboxOutput {
    Structured(EitherOutput<ConsoleOutput, MqttOutput>),
    Text,
}

#[async_trait]
impl CoreOutput<AblEvccSnapshot> for WallboxOutput {
    async fn publish(&mut self, snapshot: &AblEvccSnapshot) -> Result<()> {
        match self {
            Self::Structured(output) => output.publish(snapshot).await,
            Self::Text => {
                println!("{}", snapshot.measurements);
                Ok(())
            }
        }
    }

    async fn hardware_status(&mut self, status: HardwareStatus) -> Result<()> {
        match self {
            Self::Structured(output) => <EitherOutput<ConsoleOutput, MqttOutput> as CoreOutput<
                AblEvccSnapshot,
            >>::hardware_status(output, status)
            .await,
            Self::Text => Ok(()),
        }
    }

    async fn shutdown(&mut self) -> Result<()> {
        match self {
            Self::Structured(output) => {
                <EitherOutput<ConsoleOutput, MqttOutput> as CoreOutput<AblEvccSnapshot>>::shutdown(
                    output,
                )
                .await
            }
            Self::Text => Ok(()),
        }
    }
}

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
        command: device_daemon_core::mqtt::MqttControlMessage,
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
    output: DaemonOutput,
    interval: Duration,
    no_json: bool,
    output_format: Option<OutputFormat>,
    mqtt_config: &MqttSettings,
    daemon_config: &DaemonConfig,
) -> Result<()> {
    let interval = if interval.is_zero() {
        daemon_config.poll_interval
    } else {
        interval
    };
    let core_output_format = output_format.unwrap_or(OutputFormat::Json);

    let (output, mqtt_client, control_receiver) = match output {
        DaemonOutput::Console if no_json => (WallboxOutput::Text, None, None),
        DaemonOutput::Console => (
            WallboxOutput::Structured(EitherOutput::First(ConsoleOutput::new(core_output_format))),
            None,
            None,
        ),
        DaemonOutput::Mqtt => {
            let mut output_config = mqtt_config.core.clone();
            output_config.allow_control |= mqtt_config.allow_reset;
            let filter = format!("{}/command/#", output_config.topic);
            let mut mqtt_output = MqttOutput::new(
                &output_config,
                DEVICE_TYPE,
                core_output_format,
                Some(filter),
                true,
            )
            .context("Failed to initialize shared MQTT output")?;
            let mqtt_client = mqtt_output.client();
            let control_receiver = if mqtt_config.core.allow_control
                || mqtt_config.allow_reset
                || mqtt_config.core.allow_daemon_control
            {
                mqtt_output.take_control_receiver()
            } else {
                None
            };
            (
                WallboxOutput::Structured(EitherOutput::Second(mqtt_output)),
                Some(mqtt_client),
                control_receiver,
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
