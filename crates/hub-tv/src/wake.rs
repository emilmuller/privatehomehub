//! Wakes a device that is off but still listens for its own address, which is called Wake-on-LAN.

use std::{
    io,
    net::{IpAddr, Ipv4Addr},
};

use tokio::net::UdpSocket;

/// The port is only there because there has to be one.
const PORT: u16 = 9;

/// `adapters` such as `64:1c:ae:12:34:56`. Nothing says whether the device has heard it.
pub(crate) async fn wake(adapters: &[String], last: IpAddr) -> io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    let mut places = vec![IpAddr::from(Ipv4Addr::BROADCAST), last];
    if let IpAddr::V4(last) = last {
        // Almost every home has a network of this size, and some computers send the first one only to one of theirs.
        let [a, b, c, _] = last.octets();
        places.push(Ipv4Addr::new(a, b, c, 255).into());
    }
    let mut done = Err(io::ErrorKind::NetworkUnreachable.into());
    for adapter in adapters.iter().filter_map(|adapter| read(adapter)) {
        let mut packet = vec![0xFF; 6];
        (0..16).for_each(|_| packet.extend(adapter));
        for place in &places {
            let sent = socket.send_to(&packet, (*place, PORT)).await.map(drop);
            done = done.or(sent);
        }
    }
    done
}

/// The adapter that this computer has just talked with at an address, if the system says so.
pub(crate) fn adapter_at(address: IpAddr) -> Option<String> {
    let table = std::fs::read_to_string("/proc/net/arp").ok()?;
    in_table(&table, address)
}

fn in_table(table: &str, address: IpAddr) -> Option<String> {
    let line = table.lines().find(|line| line.split_whitespace().next() == Some(&address.to_string()))?;
    let adapter = line.split_whitespace().nth(3)?;
    read(adapter).map(|_| adapter.to_owned())
}

fn read(adapter: &str) -> Option<[u8; 6]> {
    let parts: Option<Vec<u8>> = adapter.split([':', '-']).map(|part| u8::from_str_radix(part, 16).ok()).collect();
    parts?.try_into().ok().filter(|adapter| *adapter != [0; 6])
}

#[cfg(test)]
mod tests {
    use super::{in_table, read};

    #[test]
    fn an_adapter_has_six_parts() {
        assert_eq!(read("64:1C:ae:12:34:56"), Some([0x64, 0x1C, 0xAE, 0x12, 0x34, 0x56]));
        assert_eq!(read("64-1c-ae-12-34-56"), Some([0x64, 0x1C, 0xAE, 0x12, 0x34, 0x56]));
        for wrong in ["", "none", "64:1c:ae:12:34", "00:00:00:00:00:00"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_system_knows_who_is_near() {
        let table = "IP address       HW type     Flags       HW address            Mask     Device\n\
                     192.168.1.20     0x1         0x2         64:1c:ae:12:34:56     *        end0\n\
                     192.168.1.21     0x1         0x0         00:00:00:00:00:00     *        end0\n";
        assert_eq!(in_table(table, [192, 168, 1, 20].into()).as_deref(), Some("64:1c:ae:12:34:56"));
        assert_eq!(in_table(table, [192, 168, 1, 21].into()), None);
        assert_eq!(in_table(table, [192, 168, 1, 2].into()), None);
    }
}
