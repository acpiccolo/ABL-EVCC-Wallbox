use crate::protocol::{Evcc2Firmware, Evcc2Measurements};
use device_daemon_core::TelemetryEnvelope;

pub const DEVICE_TYPE: &str = "abl_evcc";

/// Complete MQTT telemetry envelope containing an ABL EVCC snapshot.
pub type AblEvccTelemetryEnvelope = TelemetryEnvelope<AblEvccSnapshot>;

/// Device-specific payload published in `TelemetryEnvelope::values`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AblEvccSnapshot {
    pub measurements: Evcc2Measurements,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub firmware: Option<AblEvccFirmware>,
}

/// Firmware metadata included in the wallbox snapshot when available.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AblEvccFirmware {
    pub device_id: u8,
    pub pcba_version: String,
    pub firmware_major: u8,
    pub firmware_minor: u8,
    pub current_sensor_present: bool,
    pub rdc_md_enabled: bool,
    pub welding_detection_enabled: bool,
    pub outlet_enabled: bool,
}

impl From<Evcc2Firmware> for AblEvccFirmware {
    fn from(firmware: Evcc2Firmware) -> Self {
        Self {
            device_id: firmware.device_id,
            pcba_version: firmware.pcba_version.to_owned(),
            firmware_major: firmware.firmware_major,
            firmware_minor: firmware.firmware_minor,
            current_sensor_present: firmware.current_sensor_present,
            rdc_md_enabled: firmware.rdc_md_enabled,
            welding_detection_enabled: firmware.welding_detection_enabled,
            outlet_enabled: firmware.outlet_enabled,
        }
    }
}

pub type WallboxSnapshot = AblEvccSnapshot;

#[cfg(all(test, feature = "serde"))]
mod tests {
    use super::*;
    use crate::protocol::Evcc2Status;

    #[test]
    fn deserializes_abl_evcc_payload_in_shared_envelope() {
        let payload = r#"{
            "device":"abl_evcc",
            "timestamp_unix_ms":1730000000000,
            "values":{
                "measurements":{
                    "status":"Charging",
                    "ev_connected":true,
                    "duty_cycle_reduced":false,
                    "en1_closed":true,
                    "en2_closed":true,
                    "duty_cycle_permille":267,
                    "configured_current_amperes":16.0,
                    "current_l1_amperes":16.0,
                    "current_l2_amperes":15.9,
                    "current_l3_amperes":16.1,
                    "total_power_watts":11040.0
                },
                "firmware":{
                    "device_id":1,
                    "pcba_version":"170725",
                    "firmware_major":1,
                    "firmware_minor":1,
                    "current_sensor_present":true,
                    "rdc_md_enabled":true,
                    "welding_detection_enabled":true,
                    "outlet_enabled":true
                }
            }
        }"#;

        let envelope: AblEvccTelemetryEnvelope = serde_json::from_str(payload).unwrap();
        assert_eq!(envelope.device, DEVICE_TYPE);
        assert_eq!(envelope.timestamp_unix_ms, 1_730_000_000_000);
        assert_eq!(envelope.values.measurements.status, Evcc2Status::Charging);
        assert_eq!(
            envelope.values.measurements.configured_current_amperes,
            16.0
        );
        assert_eq!(envelope.values.firmware.unwrap().firmware_major, 1);
    }
}
