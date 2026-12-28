[![CI](https://github.com/acpiccolo/ABL-EVCC-Wallbox/actions/workflows/check.yml/badge.svg)](https://github.com/acpiccolo/ABL-EVCC-Wallbox/actions/workflows/check.yml)
[![dependency status](https://deps.rs/repo/github/acpiccolo/ABL-EVCC-Wallbox/status.svg)](https://deps.rs/repo/github/acpiccolo/ABL-EVCC-Wallbox)
[![CI](https://img.shields.io/badge/License-MIT-blue.svg)](https://github.com/acpiccolo/ABL-EVCC-Wallbox/blob/main/LICENSE-MIT)
[![CI](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://github.com/acpiccolo/ABL-EVCC-Wallbox/blob/main/LICENSE-APACHE)
[![CI](https://img.shields.io/badge/Conventional%20Commits-1.0.0-yellow.svg)](https://conventionalcommits.org)

# ABL eMH1 Modbus ASCII Library and Tool

This repository contains a Rust library and a command-line tool for interacting with **ABL eMH1** (and eMH2 / EVCC2/3) wallboxes via the **Modbus ASCII** protocol.

## Table of Contents
- [Hardware Requirements](#hardware-requirements)
- [Technical Documentation](#technical-documentation)
- [Technical Specifications](#technical-specifications)
- [Installation & Compilation](#installation--compilation)
- [Configuration](#configuration)
- [Command-Line Usage](#command-line-usage)
- [Operating-System Service](#operating-system-service)
- [Library Usage](#library-usage)
- [Cargo Features](#cargo-features)
- [License](#license)

## Hardware Requirements
To use this tool, you need:
- An **ABL eMH1** (or compatible EVCC2/3) wallbox.
- A **USB-to-RS485 converter** (e.g. FTDI / CH340 for local serial connection) or a **transparent Serial-to-Ethernet/WiFi gateway** (such as **Elfin EW11**, USR-TCP232, Protoss-PE11, etc.).

<p align="center">
  <img src="docs/IMG_1.jpg" alt="ABL eMH1 Wallbox" width="360" />
</p>

### Hardware Connection & RS485 Pinout
The ABL eMH1 features an internal communication interface board (`ABL 181002`) with WAGO / RJ12 terminals for RS485 communication:

<p align="center">
  <img src="docs/IMG_2.jpg" alt="ABL eMH1 RS485 Board Wiring" width="400" />
</p>

- **A** (Data+ / RS485 A): Non-inverting RS485 data line
- **B** (Data- / RS485 B): Inverting RS485 data line
- **M / GND** (Common ground): Reference ground connection between RS485 transceiver and wallbox board

## Technical Documentation
For more detailed information, please refer to the official documentation and reference guides available in the [`docs/`](./docs/) directory:
- [`Schnittstellenbeschreibung_Modbus-ASCII.pdf`](./docs/Schnittstellenbeschreibung_Modbus-ASCII.pdf) – Official ABL EVCC2/3 Modbus ASCII interface specification.
- [`ABL_eMH1_Command_and_Value_Reference_DE.md`](./docs/ABL_eMH1_Command_and_Value_Reference_DE.md) – Ausführliche Befehls-, Werte- und Register-Referenz (Deutsch) mit Glossar (CP, CS, PWM, Duty Cycle, RDC-MD, etc.).
- [`ABL_eMH1_Command_and_Value_Reference_EN.md`](./docs/ABL_eMH1_Command_and_Value_Reference_EN.md) – Comprehensive Command, Value, and Register Reference (English) with glossary and technical field definitions.
- **ABL CONFCAB Software** – Official configuration software for configuring EEPROM parameters and internal settings, available at [https://wallbox.com/ablmobility/downloads](https://wallbox.com/ablmobility/downloads).

## Technical Specifications

| Feature | Details |
|---|---|
| **Nominal Voltage** | 230/400V AC (3~) |
| **Operational Voltage** | 230V AC (1-phase) / 400V AC (3-phase) ±10% |
| **Current Control Range** | 6.0A to 80.0A per phase (in 0.1% duty cycle steps) or 0.0A (disabled) |
| **Communication Protocol** | Modbus ASCII (request starts with `:`, reply starts with `>`, LRC checksum) |
| **Baud Rates** | 9600, 19200, 38400 (default), 57600 Bd |
| **Data Format** | 8E1 (default: even parity, 8 data bits, 1 stop bit), 8N1, 8O1, 8N2 |
| **Device Slave Address** | 1 to 16 (default: 1, broadcast: 0, Modbus max: 247) |

> [!NOTE]
> **EEPROM Commands / Configuration:**
> EEPROM commands are deliberately not implemented in this library and CLI tool because they are not officially documented. To configure EEPROM parameters and internal settings, please use the official ABL configuration software **CONFCAB**, which can be downloaded from [https://wallbox.com/ablmobility/downloads](https://wallbox.com/ablmobility/downloads).

## Installation & Compilation

### Prerequisites
Ensure you have the following dependencies installed before proceeding:
- **Rust and Cargo**: Install via [rustup](https://rustup.rs/)
- **Git**: To clone the repository

### Building from Source
1. **Clone the repository**:
   ```sh
   git clone https://github.com/acpiccolo/ABL-EVCC-Wallbox.git
   cd ABL-EVCC-Wallbox
   ```
2. **Compile the project**:
   ```sh
   cargo build --release
   ```
   The compiled binary will be available at:
   ```sh
   target/release/abl-evcc
   ```
3. **(Optional) Install the binary system-wide**:
   ```sh
   cargo install --path .
   ```
   This installs `abl-evcc` to `$HOME/.cargo/bin`, making it accessible from anywhere.

## Configuration

The tracked [`config.yml`](./config.yml) contains `connection`, `daemon`, `output`,
and `mqtt` settings in one file. Use `--config <PATH>` or `-c <PATH>` to load it
from elsewhere. CLI options override the file. Invalid configuration is reported
as an error. TLS uses Rustls; the daemon keeps running if the broker is
unavailable and reconnects automatically.

### config.yml Reference

| Section | Keys | Defaults |
|---|---|---|
| `connection` | `mode`, `timeout`, `delay`, `tcp.address`, `tcp.slave`, `serial.device`, `serial.address`, `serial.baud_rate`, `serial.parity_and_stop_bit` | `mode: serial`, `timeout: 3s`, `delay: 100ms`, `tcp.address: 127.0.0.1:8899`, `tcp.slave: 1`, `/dev/ttyUSB0` (Linux) or `COM1` (Windows), `serial.address: 1`, `serial.baud_rate: 38400`, `serial.parity_and_stop_bit: 8e1` |
| `daemon` | `poll_interval` | `5s` (valid range: `1s..=24h`) |
| `output` | `mode`, `format` | `mode: console`, `format: json` |
| `mqtt` | `host`, `port`, `tls`, `username`, `password`, `topic`, `client_id`, `qos`, `keep_alive`, `allow_daemon_control`, `allow_control`, `allow_reset`, `max_current` | `localhost`, `1883`, `false`, none, `abl-evcc/garage/wallbox`, `abl-evcc-wallbox`, `0`, `30s`, `false`, `false`, `false`, `7.0` |

Serial framing accepts `8e1`, `8n1`, `8o1`, and `8n2` (uppercase spellings are
also accepted). Configuration durations use human-readable units such as
`timeout: 3s`, `delay: 100ms`, and `poll_interval: 5s`. `allow_reset` enables
the wallbox reset command independently of `allow_control`. `max_current`
limits MQTT current/power setpoints in amperes per phase and must be finite and
non-negative; the fallback when omitted is `1.0`.

### Environment Overrides

MQTT settings can be overridden with `MQTT_HOST`, `MQTT_PORT`, `MQTT_TLS`,
`MQTT_USERNAME`, `MQTT_PASSWORD`, `MQTT_TOPIC`, `MQTT_CLIENT_ID`, `MQTT_QOS`,
`MQTT_KEEP_ALIVE`, `MQTT_KEEP_ALIVE_SECS`, `MQTT_ALLOW_CONTROL`,
`MQTT_ALLOW_DAEMON_CONTROL`, `MQTT_ALLOW_RESET`, and `MQTT_MAX_CURRENT`.
`MQTT_KEEP_ALIVE` accepts human-readable durations; `MQTT_KEEP_ALIVE_SECS`
remains a backward-compatible seconds-only override. Services use the saved
config file and do not inherit the environment of the shell that installed
them.

## Command-Line Usage

Running `abl-evcc` without a connection subcommand starts the daemon using
`config.yml`. To list all available commands and their options, run
`abl-evcc --help`.

### Connection Methods

The tool provides two direct connection modes:
- **`tcp`**: Connects directly via TCP to transparent serial servers (such as **Elfin EW11**, USR-TCP232, Protoss-PE11, etc.) without requiring `socat`.
- **`serial`**: Connects via local serial devices (default: `/dev/ttyUSB0`) with configurable baud rate, parity, stop bits, address, and automatic serial delay timing verification.

#### TCP Mode (Direct Network Connection via Serial Server, e.g. Elfin EW11)
```sh
abl-evcc tcp 192.168.3.128:8899 read-status
```
Options:
- `-s, --slave <SLAVE>`: Modbus slave ID (default: `1`)

#### Serial Mode (Local Serial Port)
```sh
abl-evcc serial --device /dev/ttyUSB0 read-status
```
Configurable options:
- `-d, --device <DEVICE>`: Serial device path (default: `/dev/ttyUSB0`)
- `--baud-rate <BAUD>`: Baud rate (default: `38400`)
- `--parity-and-stop-bit <PARITY>`: Parity and stop bits (`8e1` [default], `8n1`, `8o1`, `8n2`)
- `--address <ADDRESS>`: Modbus slave address 1..16 (default: `1`)

Global options include `--config`, `--timeout`, `--delay`, `--no-json`, and
`-v`/`-vv`/`-vvv` verbosity.

### Available Commands

#### Ampere vs. Watt Definition

- **Ampere (`set-current`) per phase:**
  The wallbox uses the Control-Pilot PWM signal to indicate the maximum current per phase (6.0A to 80.0A, or 0.0A to stop). Supports sub-ampere decimal resolution (e.g. `7.5` or `6.4`) mapped to 0.1% duty cycle steps (~0.06A theoretical resolution).
- **Watts (`set-power`) applies to 3 phases:**
  For a 3-phase power supply (3 x 230V = 690V), the wattage is automatically converted to the corresponding current per phase:
  `Amperes per phase = power in watts / (3 x 230V)`
  - Example: `11000 W` -> `15.9 A` per phase
  - Example: `22000 W` -> `31.9 A` per phase
  - Example: `0 W` -> `0.0 A` (charging stopped)

#### Read Wallbox Charging Status (`read-status`)
```sh
abl-evcc tcp 192.168.3.128:8899 read-status
```

#### Read All Measurements & Diagnostics (`read-all`)
Reads firmware info, system flags, and full measurements:
```sh
abl-evcc tcp 192.168.3.128:8899 read-all
```

#### Read 3-Phase Currents & Active Power (`read-currents`)
```sh
abl-evcc tcp 192.168.3.128:8899 read-currents
```

#### Read Configured Charging Current Limit (`read-current`)
```sh
abl-evcc tcp 192.168.3.128:8899 read-current
```

#### Set Charging Current in Amperes per Phase (`set-current`)
```sh
# Set limit to 7.5 Amperes per phase:
abl-evcc tcp 192.168.3.128:8899 set-current 7.5

# Stop / halt charging (0.0 Amperes, prompts for confirmation unless -f / --force is given):
abl-evcc tcp 192.168.3.128:8899 set-current 0.0 --force
```

#### Set Charging Power in Watts for 3 Phases (`set-power`)
```sh
# Set limit to 11000 Watts (3-phase, converts to 15.9A per phase):
abl-evcc tcp 192.168.3.128:8899 set-power 11000

# Stop / halt charging (0 Watts, prompts for confirmation unless -f / --force is given):
abl-evcc tcp 192.168.3.128:8899 set-power 0 --force
```

#### Enable / Disable Charging (`enable`, `disable`)
```sh
# Enable at 16.0A per phase:
abl-evcc tcp 192.168.3.128:8899 enable 16.0

# Enable specifying 3-phase power:
abl-evcc tcp 192.168.3.128:8899 enable --power 11000

# Disable charging (prompts for confirmation unless -f / --force is given):
abl-evcc tcp 192.168.3.128:8899 disable --force
```

#### Read Firmware & Hardware Configuration (`read-firmware`)
```sh
abl-evcc tcp 192.168.3.128:8899 read-firmware
```

#### Read Wallbox System Flags & State Machine Pointer (`read-system-flags`)
```sh
abl-evcc tcp 192.168.3.128:8899 read-system-flags
```

#### Read Modbus Communication Settings (`read-modbus-settings`)
```sh
abl-evcc tcp 192.168.3.128:8899 read-modbus-settings
```

#### Wake Up Vehicle (`wake-up`)
Cycles Control Pilot state (E0 -> wait 3s -> A1) to wake up sleeping EV onboard chargers:
```sh
abl-evcc tcp 192.168.3.128:8899 wake-up
```

#### Reset Controller (`reset`)
Sends command `0x5A5A` to restart the EVCC2 controller (prompts for confirmation unless `-f / --force` is given):
```sh
abl-evcc tcp 192.168.3.128:8899 reset --force
```

### Scanning

The serial scan checks the default 38400 8E1 settings first, then other supported
baud rates and parities, probing slave ID 1, broadcast ID 0, and the requested
address range:

```sh
abl-evcc serial --device /dev/ttyUSB0 scan --force
```

The TCP scan searches slave IDs on an existing TCP connection:

```sh
abl-evcc tcp 192.168.3.128:8899 scan --max-address 31 --force
```

Both scans use `device-daemon-core` orchestration; ABL supplies the protocol
probe that recognizes its wallbox. `--max-address` defaults to 31.

### Daemon Mode and MQTT

The daemon periodically polls the wallbox and publishes measurements to an MQTT
broker or logs them to the console. Its polling interval defaults to 5 seconds
and can be changed in the configuration or with `--poll-interval`. Override the
output destination with `--output-mode console|mqtt`, and select the format
with `--format json|individual`; `--no-json` selects individual output for
console mode.

```sh
abl-evcc tcp 192.168.3.128:8899 daemon --output-mode console
abl-evcc tcp 192.168.3.128:8899 daemon --poll-interval 5s --output-mode mqtt
```

If wallbox communication is lost while the daemon is running, it retries the
TCP or serial connection with an increasing delay (up to 30 seconds). Polling
and MQTT control commands resume after reconnection.

#### MQTT Topic Contract

The daemon publishes this shared retained MQTT contract:

- `<topic>/daemon_state`: daemon status `online`/`offline`, retained at QoS 1;
  `offline` is also the MQTT Last Will.
- `<topic>/device_state`: device status `online`/`offline`/`unknown`,
  retained at QoS 1.
- `<topic>/daemon_config/poll_interval_secs`: current effective poll interval
  in seconds, retained at QoS 1.
- `<topic>/telemetry`: retained at the configured telemetry QoS, with a JSON
  envelope containing `device`, `timestamp_unix_ms`, and `values`.
- `<topic>/telemetry/<metric>`: retained individual values when
  `--format individual` is selected.
- `<topic>/command/result`: JSON command result with status and, when available,
  a request ID, resulting poll interval, or rejection/error reason.

Example envelope shape (`values` contains device-specific readings):

```json
{
  "device": "abl_evcc",
  "timestamp_unix_ms": 1730000000000,
  "values": {}
}
```

The ABL `values` object contains `measurements` and, when available, `firmware`.
The public library exposes `AblEvccSnapshot` for this payload and
`AblEvccTelemetryEnvelope` for deserializing the complete MQTT envelope.

#### Device-Specific MQTT Behavior

When `allow_control: true` is configured (default: `false`), device commands
are accepted below `<topic>/command/device/`:

- Each command accepts its existing plain value or a JSON object with `value`
  and optional `request_id`, for example `{"value":16.0,"request_id":"set-1"}`.
  The result echoes a JSON request ID; plain values receive `request_id: null`.
- `current`: Set current in amperes per phase (`16.0`, `7.5`, or `0.0` to stop); capped by `max_current`.
- `power`: Set three-phase power in watts; capped by `max_current`.
- `enable`: `true`/`on` enables at `max_current`; `false`/`off` disables.
- `wake_up`: `true`/`1` triggers the vehicle wake-up sequence.
- `reset`: `true`/`1` restarts the controller; requires `allow_reset: true`.

Reset can interrupt a charging session and has no interactive confirmation.
It can be enabled independently, but is disabled by default. Use broker ACLs to
restrict access. Control commands and telemetry polls are handled serially to
avoid concurrent access to the RS485 bus. The ABL-specific settings are
`allow_control` (`false`), `allow_daemon_control` (`false`), `allow_reset`
(`false`), and `max_current` (`7.0` A per phase in the checked-in configuration).

#### Daemon Control Commands

Daemon control is opt-in with `allow_daemon_control: true` (default: `false`).
When enabled, the daemon subscribes to `<topic>/command/daemon/#`:

- `<topic>/command/daemon/poll_interval_secs/set`: JSON such as
  `{"seconds":30,"request_id":"poll-1"}` or a plain integer such as `30`
  changes the interval until restart. Valid values are 1 second through 24
  hours.
- `<topic>/command/daemon/read_now`: an empty payload or JSON object such as
  `{"request_id":"read-1"}` requests an immediate measurement.

The daemon acknowledges commands on `<topic>/command/result`; read requests
receive `accepted`, while interval changes receive `applied`. Retained command
messages are ignored.

## Operating-System Service

The shared service commands install, start, stop, list, report status, and
uninstall daemon instances. Service scope defaults to `system`; system-wide
installation requires an explicit non-root account with `--run-as`.

```sh
abl-evcc --config /etc/abl-evcc/garage.yml service install \
  --name abl-evcc-garage --run-as wallbox
abl-evcc service list
abl-evcc service status
abl-evcc service uninstall --name abl-evcc-garage
```

Use `--scope user` for a user service; `--run-as` is only used for system
services. `service status` without `--name` shows all ABL wallbox instances,
and `service uninstall` without `--name` lists them but removes nothing.
Installing a service uses the selected configuration file and its directory as
the service working directory. Listing is supported through `systemctl` on
systemd hosts.

## Library Usage

The `abl_evcc_lib` crate provides two main ways to interact with the ABL eMH1 wallbox:

1. **Asynchronous Client**: `tokio_async::AsyncAsciiClient` for async/await Tokio applications (serial ports or direct TCP).
2. **Synchronous Client**: `tokio_sync::AsciiClient` remains available as an optional library feature for blocking applications.

### Quick Start: Synchronous Client

The optional synchronous client can be used by applications that need a blocking API.

#### Dependencies

First, add the required dependencies to your project:
```sh
cargo add abl_evcc_lib --no-default-features --features "tokio-sync,serde"
```

#### Example Usage

```rust
use abl_evcc_lib::tokio_sync::AsciiClient;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Connect to the wallbox over a transparent TCP serial server
    let mut client = AsciiClient::connect_tcp(
        "192.168.3.128:8899",
        1,
        Duration::from_secs(3),
        Duration::from_millis(100),
    )?;

    // Read full measurements (status, 3-phase currents, active power, current limit)
    let measurements = client.read_measurements()?;
    println!("Measurements:\n{}", measurements);

    // Set maximum charging current to 16.0A per phase
    client.set_current(16.0)?;

    Ok(())
}
```

### Quick Start: Asynchronous Client

```rust
use abl_evcc_lib::tokio_async::AsyncAsciiClient;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Connect via direct TCP:
    let mut tcp_client = AsyncAsciiClient::connect_tcp(
        "192.168.3.128:8899",
        1,
        Duration::from_secs(3),
        Duration::from_millis(100),
    ).await?;

    let measurements = tcp_client.read_measurements().await?;
    println!("Async TCP status: {:?}", measurements.status);

    // Or connect via asynchronous serial port (/dev/ttyUSB0):
    // let mut serial_client = AsyncAsciiClient::connect_serial(
    //     "/dev/ttyUSB0", 38400, tokio_serial::Parity::Even, tokio_serial::StopBits::One, 1,
    //     Duration::from_secs(3), Duration::from_millis(100),
    // )?;

    Ok(())
}
```

## Cargo Features

This crate uses a feature-based system to minimize dependencies. When using it as a library, you should disable default features and select only the components you need.

- **`default`**: Enables `bin-dependencies`, including the asynchronous CLI, MQTT and serialization dependencies.

### Client Features
- **`tokio-sync`**: Optional synchronous Modbus ASCII library client `tokio_sync::AsciiClient`.
- **`tokio-async`**: Asynchronous Modbus ASCII client `tokio_async::AsyncAsciiClient`, used by the CLI.

### High-Level Wrappers
- None; both clients expose their protocol operations directly. Sync and async clients are selected through the client features above.

### Utility Features
- **`serde`**: Implements `serde::Serialize` and `serde::Deserialize` for protocol data structures.
- **`telemetry`**: Exposes the public `telemetry` module with MQTT payload types without daemon dependencies.
- **`bin-dependencies`**: All features required to build the `abl-evcc` binary.

## License
Licensed under either of

 * Apache License, Version 2.0, ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
 * MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)

at your option.
