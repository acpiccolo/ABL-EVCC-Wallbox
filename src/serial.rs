use crate::commandline::ParityAndStopBit;
use abl_evcc_lib::protocol::BaudRate;
use device_daemon_core::scan::{FlowControl, Parity, SerialSettings};

pub(crate) fn parity_and_stop_bits_to_tokio(
    parity_and_stop_bit: ParityAndStopBit,
) -> (tokio_serial::Parity, tokio_serial::StopBits) {
    match parity_and_stop_bit {
        ParityAndStopBit::EvenParityOneStopBit => {
            (tokio_serial::Parity::Even, tokio_serial::StopBits::One)
        }
        ParityAndStopBit::NoParityOneStopBit => {
            (tokio_serial::Parity::None, tokio_serial::StopBits::One)
        }
        ParityAndStopBit::OddParityOneStopBit => {
            (tokio_serial::Parity::Odd, tokio_serial::StopBits::One)
        }
        ParityAndStopBit::NoParityTwoStopBits => {
            (tokio_serial::Parity::None, tokio_serial::StopBits::Two)
        }
    }
}

pub(crate) fn scan_serial_settings(
    baud: BaudRate,
    parity_and_stop_bit: ParityAndStopBit,
) -> SerialSettings {
    let (parity, stop_bits) = parity_and_stop_bits_to_tokio(parity_and_stop_bit);
    SerialSettings {
        baud_rate: baud.as_u32(),
        data_bits: 8,
        parity: match parity {
            tokio_serial::Parity::None => Parity::None,
            tokio_serial::Parity::Even => Parity::Even,
            tokio_serial::Parity::Odd => Parity::Odd,
        },
        stop_bits: match stop_bits {
            tokio_serial::StopBits::One => 1,
            tokio_serial::StopBits::Two => 2,
        },
        flow_control: FlowControl::None,
    }
}

pub(crate) fn serial_scan_to_tokio(
    settings: SerialSettings,
) -> (tokio_serial::Parity, tokio_serial::StopBits) {
    let parity = match settings.parity {
        Parity::None => tokio_serial::Parity::None,
        Parity::Even => tokio_serial::Parity::Even,
        Parity::Odd => tokio_serial::Parity::Odd,
    };
    let stop_bits = match settings.stop_bits {
        1 => tokio_serial::StopBits::One,
        _ => tokio_serial::StopBits::Two,
    };
    (parity, stop_bits)
}

pub(crate) fn serial_settings_label(settings: SerialSettings) -> &'static str {
    match (settings.parity, settings.stop_bits) {
        (Parity::Even, 1) => "8E1",
        (Parity::None, 1) => "8N1",
        (Parity::Odd, 1) => "8O1",
        (Parity::None, 2) => "8N2",
        _ => "unsupported serial settings",
    }
}
