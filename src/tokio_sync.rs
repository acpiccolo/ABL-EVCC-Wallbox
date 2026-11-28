//! Synchronous client and low-level functions for communicating with ABL eMH1 (EVCC2/3) wallboxes.
//!
//! Provides the Modbus ASCII client [`AsciiClient`] and stateless helper struct [`Evcc2`].

use crate::protocol::{
    amperes_to_evcc2_duty_cycle, decode_ascii_frame, encode_ascii_frame, evcc2_registers,
    power_watts_to_amperes, Evcc2Firmware, Evcc2Measurements, Evcc2ModbusSettings, Evcc2Status,
    Evcc2SystemFlags,
};
use anyhow::{bail, Context, Result};
use log::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

enum AsciiTransport {
    Serial(Box<dyn tokio_serial::SerialPort>),
    Tcp(TcpStream),
}

#[derive(Debug, Clone)]
enum ReconnectConfig {
    Tcp(SocketAddr),
    Serial {
        device: String,
        baud_rate: u32,
        parity: tokio_serial::Parity,
        stop_bits: tokio_serial::StopBits,
    },
}

impl std::fmt::Debug for AsciiTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Serial(_) => write!(f, "AsciiTransport::Serial"),
            Self::Tcp(t) => f.debug_tuple("AsciiTransport::Tcp").field(t).finish(),
        }
    }
}

impl std::io::Read for AsciiTransport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Serial(s) => s.read(buf),
            Self::Tcp(t) => t.read(buf),
        }
    }
}

impl std::io::Write for AsciiTransport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Serial(s) => s.write(buf),
            Self::Tcp(t) => t.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Serial(s) => s.flush(),
            Self::Tcp(t) => t.flush(),
        }
    }
}

/// A synchronous client for communicating with ABL EVCC controllers via Modbus ASCII.
#[derive(Debug)]
pub struct AsciiClient {
    reader: BufReader<AsciiTransport>,
    slave_id: u8,
    timeout: Duration,
    delay: Duration,
    reconnect_config: Option<ReconnectConfig>,
}

impl AsciiClient {
    /// Create a client directly from an opened serial port with specified `slave_id`.
    ///
    /// The timeout is determined automatically from the configured `port.timeout()`.
    /// If `port.timeout()` is zero, a default timeout of 5 seconds is applied.
    pub fn from_serial(
        mut port: Box<dyn tokio_serial::SerialPort>,
        slave_id: u8,
        delay: Duration,
    ) -> Result<Self> {
        let mut timeout = port.timeout();
        if timeout.is_zero() {
            timeout = Duration::from_secs(5);
            port.set_timeout(timeout)
                .with_context(|| "Failed to set default serial port timeout")?;
        }
        Ok(Self {
            reader: BufReader::new(AsciiTransport::Serial(port)),
            slave_id,
            timeout,
            delay,
            reconnect_config: None,
        })
    }

    /// Create a client directly from an established TCP stream with specified `slave_id`.
    ///
    /// The timeout is determined automatically from the stream's configured `read_timeout` and `write_timeout`.
    /// If read and write timeouts are not equal or only one is set, both are synchronized.
    /// If neither is set, a default timeout of 5 seconds is configured for both.
    pub fn from_tcp(stream: TcpStream, slave_id: u8, delay: Duration) -> Result<Self> {
        let r_timeout = stream
            .read_timeout()
            .with_context(|| "Failed to get TCP read timeout")?;
        let w_timeout = stream
            .write_timeout()
            .with_context(|| "Failed to get TCP write timeout")?;

        let timeout = match (r_timeout, w_timeout) {
            (Some(r), Some(w)) if r == w && !r.is_zero() => r,
            (Some(r), _) if !r.is_zero() => {
                stream
                    .set_write_timeout(Some(r))
                    .with_context(|| "Failed to synchronize TCP write timeout")?;
                r
            }
            (_, Some(w)) if !w.is_zero() => {
                stream
                    .set_read_timeout(Some(w))
                    .with_context(|| "Failed to synchronize TCP read timeout")?;
                w
            }
            _ => {
                let default_timeout = Duration::from_secs(5);
                stream
                    .set_read_timeout(Some(default_timeout))
                    .with_context(|| "Failed to set default TCP read timeout")?;
                stream
                    .set_write_timeout(Some(default_timeout))
                    .with_context(|| "Failed to set default TCP write timeout")?;
                default_timeout
            }
        };

        Ok(Self {
            reader: BufReader::new(AsciiTransport::Tcp(stream)),
            slave_id,
            timeout,
            delay,
            reconnect_config: None,
        })
    }

    /// Connect via serial device path (e.g. `/dev/ttyUSB0`, default 38400 8E1).
    pub fn connect_serial(
        device: &str,
        baud_rate: u32,
        parity: tokio_serial::Parity,
        stop_bits: tokio_serial::StopBits,
        slave_id: u8,
        timeout: Duration,
        delay: Duration,
    ) -> Result<Self> {
        trace!("Opening Modbus ASCII serial port {device} at {baud_rate} baud");
        let port = tokio_serial::new(device, baud_rate)
            .parity(parity)
            .stop_bits(stop_bits)
            .data_bits(tokio_serial::DataBits::Eight)
            .timeout(timeout)
            .open()
            .with_context(|| format!("Failed to open serial device {device}"))?;

        let mut client = Self::from_serial(port, slave_id, delay)?;
        client.reconnect_config = Some(ReconnectConfig::Serial {
            device: device.to_owned(),
            baud_rate,
            parity,
            stop_bits,
        });
        Ok(client)
    }

    /// Connect via TCP (e.g. to serial-to-ethernet bridge like Elfin EW11 at `192.168.3.128:8899`).
    pub fn connect_tcp(
        tcp_addr: &str,
        slave_id: u8,
        timeout: Duration,
        delay: Duration,
    ) -> Result<Self> {
        trace!("Connecting to Modbus ASCII TCP bridge at {tcp_addr}");
        let socket_addr: SocketAddr = tcp_addr
            .parse()
            .with_context(|| format!("Cannot parse TCP socket address: {tcp_addr}"))?;

        let stream = TcpStream::connect_timeout(&socket_addr, timeout)
            .with_context(|| format!("Failed to connect to TCP server {tcp_addr}"))?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;

        let mut client = Self::from_tcp(stream, slave_id, delay)?;
        client.reconnect_config = Some(ReconnectConfig::Tcp(socket_addr));
        Ok(client)
    }

    /// Reopen the TCP or serial connection created by [`connect_tcp`](Self::connect_tcp) or
    /// [`connect_serial`](Self::connect_serial).
    ///
    /// Clients created from an already-open stream with [`from_tcp`](Self::from_tcp) or
    /// [`from_serial`](Self::from_serial) do not retain connection details and cannot reconnect.
    pub fn reconnect(&mut self) -> Result<()> {
        let connection = self
            .reconnect_config
            .clone()
            .context("Cannot reconnect a client created from an existing stream")?;

        let transport = match connection {
            ReconnectConfig::Tcp(address) => {
                let stream = TcpStream::connect_timeout(&address, self.timeout)
                    .with_context(|| format!("Failed to reconnect to TCP server {address}"))?;
                stream
                    .set_read_timeout(Some(self.timeout))
                    .context("Failed to set TCP read timeout after reconnect")?;
                stream
                    .set_write_timeout(Some(self.timeout))
                    .context("Failed to set TCP write timeout after reconnect")?;
                AsciiTransport::Tcp(stream)
            }
            ReconnectConfig::Serial {
                device,
                baud_rate,
                parity,
                stop_bits,
            } => {
                let port = tokio_serial::new(&device, baud_rate)
                    .parity(parity)
                    .stop_bits(stop_bits)
                    .data_bits(tokio_serial::DataBits::Eight)
                    .timeout(self.timeout)
                    .open()
                    .with_context(|| format!("Failed to reopen serial device {device}"))?;
                AsciiTransport::Serial(port)
            }
        };
        self.reader = BufReader::new(transport);
        Ok(())
    }

    /// Returns the currently configured slave ID.
    pub fn slave_id(&self) -> u8 {
        self.slave_id
    }

    /// Updates the target slave ID for subsequent Modbus requests.
    pub fn set_slave_id(&mut self, slave_id: u8) {
        self.slave_id = slave_id;
    }

    /// Returns the currently configured inter-frame delay.
    pub fn delay(&self) -> Duration {
        self.delay
    }

    /// Sets the inter-frame delay duration.
    pub fn set_delay(&mut self, delay: Duration) {
        self.delay = delay;
    }

    /// Returns the current timeout.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Updates the timeout on the underlying transport.
    pub fn set_timeout(&mut self, timeout: Duration) -> Result<()> {
        self.timeout = timeout;
        match self.reader.get_mut() {
            AsciiTransport::Serial(s) => {
                s.set_timeout(timeout)
                    .with_context(|| "Failed to update serial timeout")?;
            }
            AsciiTransport::Tcp(t) => {
                t.set_read_timeout(Some(timeout))
                    .with_context(|| "Failed to update TCP read timeout")?;
                t.set_write_timeout(Some(timeout))
                    .with_context(|| "Failed to update TCP write timeout")?;
            }
        }
        Ok(())
    }

    /// Send a raw Modbus ASCII request and receive the verified response payload.
    fn transaction(&mut self, function_code: u8, request_payload: &[u8]) -> Result<Vec<u8>> {
        let frame = encode_ascii_frame(self.slave_id, function_code, request_payload, ':');
        trace!("Modbus ASCII send: {:?}", frame.trim());

        let transport = self.reader.get_mut();
        transport
            .write_all(frame.as_bytes())
            .with_context(|| "Failed to write Modbus ASCII request")?;
        transport
            .flush()
            .with_context(|| "Failed to flush Modbus ASCII stream")?;

        let mut line = String::new();
        self.reader.read_line(&mut line).with_context(|| {
            "Failed to read Modbus ASCII response (timed out or connection closed)"
        })?;

        trace!("Modbus ASCII recv: {:?}", line.trim());
        let (dev_id, fc, payload) = decode_ascii_frame(&line)
            .with_context(|| format!("Failed to decode response frame: {:?}", line.trim()))?;

        if dev_id != self.slave_id {
            bail!(crate::Error::SlaveIdMismatch {
                expected: self.slave_id,
                received: dev_id,
            });
        }

        if fc != function_code {
            bail!(crate::Error::FunctionCodeMismatch {
                expected: function_code,
                received: fc,
            });
        }

        Ok(payload)
    }

    /// Read holding registers (Function Code 0x03) with retry.
    fn read_holding_registers(&mut self, start_reg: u16, qty: u16) -> Result<Vec<u8>> {
        let mut req = Vec::with_capacity(4);
        req.extend_from_slice(&start_reg.to_be_bytes());
        req.extend_from_slice(&qty.to_be_bytes());

        let mut last_err = None;
        for attempt in 1..=2 {
            if attempt > 1 {
                std::thread::sleep(self.delay);
            }
            match self.transaction(0x03, &req) {
                Ok(payload) => {
                    if payload.is_empty() {
                        bail!(crate::Error::EmptyPayload);
                    }
                    let byte_count = payload[0] as usize;
                    let data = &payload[1..];
                    if data.len() < byte_count {
                        bail!(crate::Error::IncompletePayload {
                            expected: byte_count,
                            received: data.len(),
                        });
                    }
                    return Ok(data[..byte_count].to_vec());
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        Err(last_err.unwrap())
    }

    /// Write multiple holding registers (Function Code 0x10) with retry.
    fn write_multiple_registers(&mut self, start_reg: u16, words: &[u16]) -> Result<()> {
        let mut req = Vec::with_capacity(5 + words.len() * 2);
        req.extend_from_slice(&start_reg.to_be_bytes());
        req.extend_from_slice(&(words.len() as u16).to_be_bytes());
        req.push((words.len() * 2) as u8);
        for w in words {
            req.extend_from_slice(&w.to_be_bytes());
        }

        let mut last_err = None;
        for _ in 0..2 {
            match self.transaction(0x10, &req) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(self.delay);
                }
            }
        }

        Err(last_err.unwrap())
    }

    /// Read EVCC2 firmware and hardware information (Register 0x0001, 2 words).
    pub fn read_firmware(&mut self) -> Result<Evcc2Firmware> {
        let bytes = self.read_holding_registers(evcc2_registers::REG_FIRMWARE, 2)?;
        Evcc2Firmware::decode(&bytes).with_context(|| "Failed to parse EVCC2 firmware info")
    }

    /// Read EVCC2 charging status (Register 0x0004, 1 word).
    pub fn read_status(&mut self) -> Result<Evcc2Status> {
        let bytes = self.read_holding_registers(evcc2_registers::REG_STATUS, 1)?;
        if bytes.len() < 2 {
            bail!("Invalid response length for status register");
        }
        Ok(Evcc2Status::from_raw(bytes[1]))
    }

    /// Read EVCC2 complete measurements and currents (Register 0x002E, 5 words).
    pub fn read_measurements(&mut self) -> Result<Evcc2Measurements> {
        let bytes = self.read_holding_registers(evcc2_registers::REG_STATUS_LONG, 5)?;
        Evcc2Measurements::decode(&bytes).with_context(|| "Failed to parse EVCC2 measurement data")
    }

    /// Read currently configured charging current limit / duty cycle (Register 0x0014, 1 word).
    pub fn read_configured_current(&mut self) -> Result<(f32, u16)> {
        let bytes = self.read_holding_registers(evcc2_registers::REG_AMPS_CONFIG, 1)?;
        if bytes.len() < 2 {
            bail!("Invalid response length for current configuration register");
        }
        let duty = u16::from_be_bytes([bytes[0], bytes[1]]);
        let amps = if duty == evcc2_registers::AMPS_DISABLED || duty == 0 {
            0.0
        } else {
            (duty as f32 * 0.06 * 10.0).round() / 10.0
        };
        Ok((amps, duty))
    }

    /// Set charging current limit in Amperes per phase (6.0..=80.0A or 0.0 to stop/disable).
    pub fn set_current(&mut self, amperes: f32) -> Result<()> {
        let duty = amperes_to_evcc2_duty_cycle(amperes);
        trace!("Setting charging current {amperes:.1}A per phase -> duty cycle code {duty}");
        self.write_multiple_registers(evcc2_registers::REG_AMPS_CONFIG, &[duty])
            .with_context(|| format!("Failed to set charging current to {amperes:.1}A"))
    }

    /// Set charging power in Watts total for 3 phases (converts to Amperes per phase at 3x230V).
    pub fn set_power(&mut self, watts: u32) -> Result<()> {
        let amps = power_watts_to_amperes(watts);
        self.set_current(amps)
    }

    /// Enable charging (resumes charging at specified Amperes, or 16.0A default).
    pub fn enable(&mut self, amperes: Option<f32>) -> Result<()> {
        let amps = amperes.unwrap_or(16.0);
        self.set_current(amps)
    }

    /// Disable charging (halts charging / sets duty cycle to disabled 0x03E8).
    pub fn disable(&mut self) -> Result<()> {
        self.set_current(0.0)
    }

    /// Read Modbus communication settings (Register 0x0003, 1 word).
    pub fn read_modbus_settings(&mut self) -> Result<Evcc2ModbusSettings> {
        let bytes = self.read_holding_registers(evcc2_registers::REG_MODBUS_SETTINGS, 1)?;
        Evcc2ModbusSettings::decode(&bytes).with_context(|| "Failed to parse EVCC2 Modbus settings")
    }

    /// Read system flags and state machine pointer (Register 0x0006, 2 words).
    pub fn read_system_flags(&mut self) -> Result<Evcc2SystemFlags> {
        let bytes = self.read_holding_registers(evcc2_registers::REG_SYSTEM_FLAGS, 2)?;
        Evcc2SystemFlags::decode(&bytes).with_context(|| "Failed to parse EVCC2 system flags")
    }

    /// Reset wallbox charge controller (Register 0x0005, value 0x5A5A).
    pub fn reset(&mut self) -> Result<()> {
        trace!("Sending reset command (0x5A5A) to EVCC2 controller");
        self.write_multiple_registers(evcc2_registers::REG_MODIFY_STATE, &[0x5A5A])
            .with_context(|| "Failed to send reset command to wallbox")
    }

    /// Wake up the vehicle by toggling state E0 (outlet disabled) -> A1 (waiting for EV).
    pub fn wake_up(&mut self) -> Result<()> {
        trace!("Sending wake-up sequence: jump to state E0E0");
        self.write_multiple_registers(evcc2_registers::REG_MODIFY_STATE, &[0xE0E0])?;
        std::thread::sleep(Duration::from_secs(3));
        trace!("Jump back to state A1A1");
        self.write_multiple_registers(evcc2_registers::REG_MODIFY_STATE, &[0xA1A1])?;
        Ok(())
    }
}
