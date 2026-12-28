use crate::commandline::ParityAndStopBit;
use abl_evcc_lib::protocol::BaudRate;
use device_daemon_core::scan::{Parity, SerialSettings};

pub(crate) fn scan_serial_settings(
    baud: BaudRate,
    parity_and_stop_bit: ParityAndStopBit,
) -> SerialSettings {
    let (parity, stop_bits) = match parity_and_stop_bit {
        ParityAndStopBit::EvenParityOneStopBit => (Parity::Even, 1),
        ParityAndStopBit::NoParityOneStopBit => (Parity::None, 1),
        ParityAndStopBit::OddParityOneStopBit => (Parity::Odd, 1),
        ParityAndStopBit::NoParityTwoStopBits => (Parity::None, 2),
    };
    SerialSettings::new(baud.as_u32(), parity, stop_bits)
}

pub(crate) fn parity_and_stop_bits_to_tokio(
    parity_and_stop_bit: ParityAndStopBit,
) -> (tokio_serial::Parity, tokio_serial::StopBits) {
    let settings = scan_serial_settings(BaudRate::B9600, parity_and_stop_bit);
    (settings.tokio_parity(), settings.tokio_stop_bits())
}
