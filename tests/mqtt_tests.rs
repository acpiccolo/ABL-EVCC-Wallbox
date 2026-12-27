#![cfg(feature = "bin-dependencies")]

use serde::Deserialize;

#[derive(Deserialize, Debug, PartialEq)]
struct TestMqttConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub tls: bool,
    #[serde(default = "default_topic")]
    pub topic: String,
    #[serde(default = "default_allow_control")]
    pub allow_control: bool,
    #[serde(default)]
    pub allow_daemon_control: bool,
    #[serde(default)]
    pub allow_reset: bool,
    #[serde(default = "default_max_current")]
    pub max_current: f32,
}

fn default_host() -> String {
    "localhost".into()
}

fn default_port() -> u16 {
    1883
}

fn default_topic() -> String {
    "abl-evcc".into()
}

fn default_allow_control() -> bool {
    false
}

fn default_max_current() -> f32 {
    1.0
}

#[cfg(all(test, feature = "bin-dependencies"))]
mod mqtt_config_tests {
    use super::*;

    #[test]
    fn test_mqtt_config_defaults() {
        let yaml = r#"
host: "localhost"
"#;
        let config: TestMqttConfig = yaml_serde::from_str(yaml).unwrap();
        assert_eq!(config.host, "localhost");
        assert_eq!(config.port, 1883);
        assert!(!config.tls);
        assert_eq!(config.topic, "abl-evcc");
        assert!(!config.allow_control);
        assert!(!config.allow_daemon_control);
        assert!(!config.allow_reset);
        assert_eq!(config.max_current, 1.0);
    }

    #[test]
    fn test_mqtt_config_custom_values() {
        let yaml = r#"
host: "192.168.1.50"
port: 1884
tls: true
topic: "custom/wallbox"
allow_control: true
allow_daemon_control: true
allow_reset: true
max_current: 16.5
"#;
        let config: TestMqttConfig = yaml_serde::from_str(yaml).unwrap();
        assert_eq!(config.host, "192.168.1.50");
        assert_eq!(config.port, 1884);
        assert!(config.tls);
        assert_eq!(config.topic, "custom/wallbox");
        assert!(config.allow_control);
        assert!(config.allow_daemon_control);
        assert!(config.allow_reset);
        assert_eq!(config.max_current, 16.5);
    }
}
