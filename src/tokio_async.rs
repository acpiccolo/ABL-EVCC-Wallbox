//! Asynchronous client and low-level functions for communicating with ABL eMH1 (EVCC2/3) wallboxes.
//!
//! Provides the asynchronous Modbus ASCII client [`AsyncAsciiClient`] and stateless helper struct [`Evcc2Async`],
//! supporting both direct TCP connections and asynchronous serial ports (`tokio_serial::SerialStream`).

use crate::protocol::{
    amperes_to_evcc2_duty_cycle, decode_ascii_frame, encode_ascii_frame, evcc2_registers,
    power_watts_to_amperes, Evcc2Firmware, Evcc2Measurements, Evcc2ModbusSettings, Evcc2Status,
    Evcc2SystemFlags,
};
use anyhow::{bail, Context, Result};
use std::{
    net::SocketAddr,
    pin::Pin,
    task::{Context as TaskContext, Poll},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::TcpStream;
use tokio_serial::SerialStream;

/// Asynchronous transport supporting either a network TCP stream or an asynchronous serial port.
#[derive(Debug)]
enum AsyncAsciiTransport {
    Tcp(TcpStream),
    Serial(SerialStream),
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

impl AsyncRead for AsyncAsciiTransport {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(t) => Pin::new(t).poll_read(cx, buf),
            Self::Serial(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for AsyncAsciiTransport {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(t) => Pin::new(t).poll_write(cx, buf),
            Self::Serial(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(t) => Pin::new(t).poll_flush(cx),
            Self::Serial(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(t) => Pin::new(t).poll_shutdown(cx),
            Self::Serial(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// An asynchronous Modbus ASCII client for ABL EVCC2/3 controllers.
#[derive(Debug)]
pub struct AsyncAsciiClient {
    reader: BufReader<AsyncAsciiTransport>,
    slave_id: u8,
    delay: Duration,
    timeout: Duration,
    reconnect_config: Option<ReconnectConfig>,
}

impl AsyncAsciiClient {
    /// Create an asynchronous client directly from an opened asynchronous serial stream with specified `slave_id`.
    pub fn from_serial(
        stream: SerialStream,
        slave_id: u8,
        timeout: Duration,
        delay: Duration,
    ) -> Self {
        Self {
            reader: BufReader::new(AsyncAsciiTransport::Serial(stream)),
            slave_id,
            delay,
            timeout,
            reconnect_config: None,
        }
    }

    /// Create an asynchronous client directly from an established asynchronous TCP stream with specified `slave_id`.
    pub fn from_tcp(stream: TcpStream, slave_id: u8, timeout: Duration, delay: Duration) -> Self {
        Self {
            reader: BufReader::new(AsyncAsciiTransport::Tcp(stream)),
            slave_id,
            delay,
            timeout,
            reconnect_config: None,
        }
    }

    /// Connect via direct TCP with explicit connect/read timeout to a transparent serial-to-ethernet server (e.g. `192.168.3.128:8899`).
    pub async fn connect_tcp(
        tcp_addr: &str,
        slave_id: u8,
        timeout: Duration,
        delay: Duration,
    ) -> Result<Self> {
        let socket_addr: SocketAddr = tcp_addr
            .parse()
            .with_context(|| format!("Cannot parse TCP socket address: {tcp_addr}"))?;
        let stream = tokio::time::timeout(timeout, TcpStream::connect(&socket_addr))
            .await
            .with_context(|| format!("Connection timed out to async TCP server {tcp_addr}"))?
            .with_context(|| format!("Failed to connect to async TCP server {tcp_addr}"))?;

        let mut client = Self::from_tcp(stream, slave_id, timeout, delay);
        client.reconnect_config = Some(ReconnectConfig::Tcp(socket_addr));
        Ok(client)
    }

    /// Connect via asynchronous serial port with explicit timeout (e.g. `/dev/ttyUSB0`, 38400 8E1).
    pub fn connect_serial(
        device: &str,
        baud_rate: u32,
        parity: tokio_serial::Parity,
        stop_bits: tokio_serial::StopBits,
        slave_id: u8,
        timeout: Duration,
        delay: Duration,
    ) -> Result<Self> {
        let builder = tokio_serial::new(device, baud_rate)
            .parity(parity)
            .stop_bits(stop_bits)
            .data_bits(tokio_serial::DataBits::Eight);
        let stream = SerialStream::open(&builder)
            .with_context(|| format!("Failed to open async serial port {device}"))?;

        let mut client = Self::from_serial(stream, slave_id, timeout, delay);
        client.reconnect_config = Some(ReconnectConfig::Serial {
            device: device.to_owned(),
            baud_rate,
            parity,
            stop_bits,
        });
        Ok(client)
    }

    /// Reopen the TCP or serial connection created by [`connect_tcp`](Self::connect_tcp) or
    /// [`connect_serial`](Self::connect_serial).
    ///
    /// Clients created from an already-open stream with [`from_tcp`](Self::from_tcp) or
    /// [`from_serial`](Self::from_serial) do not retain connection details and cannot reconnect.
    pub async fn reconnect(&mut self) -> Result<()> {
        let connection = self
            .reconnect_config
            .clone()
            .context("Cannot reconnect a client created from an existing stream")?;

        let transport = match connection {
            ReconnectConfig::Tcp(address) => {
                let stream = tokio::time::timeout(self.timeout, TcpStream::connect(address))
                    .await
                    .with_context(|| format!("Connection timed out to async TCP server {address}"))?
                    .with_context(|| {
                        format!("Failed to reconnect to async TCP server {address}")
                    })?;
                AsyncAsciiTransport::Tcp(stream)
            }
            ReconnectConfig::Serial {
                device,
                baud_rate,
                parity,
                stop_bits,
            } => {
                let builder = tokio_serial::new(&device, baud_rate)
                    .parity(parity)
                    .stop_bits(stop_bits)
                    .data_bits(tokio_serial::DataBits::Eight);
                let stream = SerialStream::open(&builder)
                    .with_context(|| format!("Failed to reopen async serial port {device}"))?;
                AsyncAsciiTransport::Serial(stream)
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

    /// Sets the timeout duration for asynchronous Modbus transactions.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Send a raw Modbus ASCII request and receive the verified response payload asynchronously.
    async fn transaction(&mut self, function_code: u8, request_payload: &[u8]) -> Result<Vec<u8>> {
        let frame = encode_ascii_frame(self.slave_id, function_code, request_payload, ':');
        let transport = self.reader.get_mut();
        tokio::time::timeout(self.timeout, transport.write_all(frame.as_bytes()))
            .await
            .with_context(|| "Timeout writing async Modbus ASCII request")?
            .with_context(|| "Failed to write async Modbus ASCII request")?;
        tokio::time::timeout(self.timeout, transport.flush())
            .await
            .with_context(|| "Timeout flushing async Modbus ASCII stream")?
            .with_context(|| "Failed to flush async Modbus ASCII stream")?;

        let mut line = String::new();
        tokio::time::timeout(self.timeout, self.reader.read_line(&mut line))
            .await
            .with_context(|| "Timeout reading async Modbus ASCII response")?
            .with_context(|| "Failed to read async Modbus ASCII response")?;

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

    /// Read holding registers asynchronously with retry.
    async fn read_holding_registers(&mut self, start_reg: u16, qty: u16) -> Result<Vec<u8>> {
        let mut req = Vec::with_capacity(4);
        req.extend_from_slice(&start_reg.to_be_bytes());
        req.extend_from_slice(&qty.to_be_bytes());

        let mut last_err = None;
        for attempt in 1..=2 {
            if attempt > 1 {
                tokio::time::sleep(self.delay).await;
            }
            match self.transaction(0x03, &req).await {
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

    /// Write multiple registers asynchronously with retry.
    async fn write_multiple_registers(&mut self, start_reg: u16, words: &[u16]) -> Result<()> {
        let mut req = Vec::with_capacity(5 + words.len() * 2);
        req.extend_from_slice(&start_reg.to_be_bytes());
        req.extend_from_slice(&(words.len() as u16).to_be_bytes());
        req.push((words.len() * 2) as u8);
        for w in words {
            req.extend_from_slice(&w.to_be_bytes());
        }

        let mut last_err = None;
        for _ in 0..2 {
            match self.transaction(0x10, &req).await {
                Ok(_) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    tokio::time::sleep(self.delay).await;
                }
            }
        }
        Err(last_err.unwrap())
    }

    /// Read firmware info asynchronously.
    pub async fn read_firmware(&mut self) -> Result<Evcc2Firmware> {
        let bytes = self
            .read_holding_registers(evcc2_registers::REG_FIRMWARE, 2)
            .await?;
        Evcc2Firmware::decode(&bytes).with_context(|| "Failed to parse EVCC2 firmware info")
    }

    /// Read Modbus settings asynchronously.
    pub async fn read_modbus_settings(&mut self) -> Result<Evcc2ModbusSettings> {
        let bytes = self
            .read_holding_registers(evcc2_registers::REG_MODBUS_SETTINGS, 1)
            .await?;
        Evcc2ModbusSettings::decode(&bytes).with_context(|| "Failed to parse EVCC2 Modbus settings")
    }

    /// Read vehicle charging status asynchronously.
    pub async fn read_status(&mut self) -> Result<Evcc2Status> {
        let bytes = self
            .read_holding_registers(evcc2_registers::REG_STATUS, 1)
            .await?;
        if bytes.len() < 2 {
            bail!("Invalid response length for status register");
        }
        Ok(Evcc2Status::from_raw(bytes[1]))
    }

    /// Read system flags asynchronously.
    pub async fn read_system_flags(&mut self) -> Result<Evcc2SystemFlags> {
        let bytes = self
            .read_holding_registers(evcc2_registers::REG_SYSTEM_FLAGS, 2)
            .await?;
        Evcc2SystemFlags::decode(&bytes).with_context(|| "Failed to parse EVCC2 system flags")
    }

    /// Read currently configured current limit asynchronously.
    pub async fn read_configured_current(&mut self) -> Result<(f32, u16)> {
        let bytes = self
            .read_holding_registers(evcc2_registers::REG_AMPS_CONFIG, 1)
            .await?;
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

    /// Read measurements and 3-phase currents asynchronously.
    pub async fn read_measurements(&mut self) -> Result<Evcc2Measurements> {
        let bytes = self
            .read_holding_registers(evcc2_registers::REG_STATUS_LONG, 5)
            .await?;
        Evcc2Measurements::decode(&bytes).with_context(|| "Failed to parse EVCC2 measurement data")
    }

    /// Set charging current limit asynchronously in Amperes per phase (6.0..=80.0A or 0.0 to stop/disable).
    pub async fn set_current(&mut self, amperes: f32) -> Result<()> {
        let duty = amperes_to_evcc2_duty_cycle(amperes);
        self.write_multiple_registers(evcc2_registers::REG_AMPS_CONFIG, &[duty])
            .await
    }

    /// Set charging power asynchronously in Watts total for 3 phases (converts to Amperes at 3x230V).
    pub async fn set_power(&mut self, watts: u32) -> Result<()> {
        let amps = power_watts_to_amperes(watts);
        self.set_current(amps).await
    }

    /// Enable charging asynchronously (resumes charging at specified Amperes, or 16.0A default).
    pub async fn enable(&mut self, amperes: Option<f32>) -> Result<()> {
        let amps = amperes.unwrap_or(16.0);
        self.set_current(amps).await
    }

    /// Disable charging asynchronously.
    pub async fn disable(&mut self) -> Result<()> {
        self.set_current(0.0).await
    }

    /// Wake up vehicle asynchronously via Control Pilot sequence (E0 -> wait 3s -> A1).
    pub async fn wake_up(&mut self) -> Result<()> {
        self.write_multiple_registers(evcc2_registers::REG_MODIFY_STATE, &[0xE0E0])
            .await?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        self.write_multiple_registers(evcc2_registers::REG_MODIFY_STATE, &[0xA1A1])
            .await?;
        Ok(())
    }

    /// Reset charge controller asynchronously.
    pub async fn reset(&mut self) -> Result<()> {
        self.write_multiple_registers(evcc2_registers::REG_MODIFY_STATE, &[0x5A5A])
            .await
    }
}
