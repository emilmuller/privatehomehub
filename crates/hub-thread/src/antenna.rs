//! Which antennas are plugged in.

use std::io;

use serialport::{SerialPortType, available_ports};

/// The numbers that USB devices have, of the maker and the product, and what people call them.
const KNOWN: [((u16, u16), &str); 3] = [
    ((0x303A, 0x4001), "Home Assistant Connect ZBT-2"),
    ((0x303A, 0x831A), "Home Assistant Connect ZBT-2"),
    // The chip in it is in many other things as well, so this one comes last.
    ((0x10C4, 0xEA60), "Home Assistant Connect ZBT-1"),
];

/// A radio on a USB port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Antenna {
    /// Such as `COM4` or `/dev/ttyACM0`.
    pub path: String,
    pub model: &'static str,
}

impl Antenna {
    /// All that are plugged in, the surest first.
    pub fn all() -> io::Result<Vec<Self>> {
        let ports = available_ports().map_err(io::Error::from)?;
        let mut found: Vec<(usize, Self)> = ports
            .into_iter()
            .filter_map(|port| {
                let SerialPortType::UsbPort(usb) = port.port_type else { return None };
                let place = KNOWN.iter().position(|(numbers, _)| *numbers == (usb.vid, usb.pid))?;
                Some((place, Self { path: port.port_name, model: KNOWN[place].1 }))
            })
            .collect();
        found.sort_by_key(|(place, _)| *place);
        Ok(found.into_iter().map(|(_, antenna)| antenna).collect())
    }
}
