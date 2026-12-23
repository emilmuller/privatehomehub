//! One socket for each address of this device. Which of them leads to the other side is found out by `hub-line`.

use std::{
    collections::HashMap,
    io::ErrorKind,
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use socket2::{Domain, Protocol, Socket, Type};

/// A whole picture arrives at once, and must fit even if this device is busy with something else.
const BUFFER: usize = 4 * 1024 * 1024;
/// More addresses do not make it likelier to find a way.
const MOST: usize = 12;

pub struct Sockets {
    all: HashMap<SocketAddr, UdpSocket>,
    stop: Arc<AtomicBool>,
}

fn is_useful(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => !address.is_loopback() && !address.is_link_local() && !address.is_unspecified(),
        IpAddr::V6(address) => !address.is_loopback() && !address.is_unicast_link_local() && !address.is_unspecified(),
    }
}

fn open(address: IpAddr) -> std::io::Result<(SocketAddr, UdpSocket)> {
    let place = SocketAddr::new(address, 0);
    let socket = Socket::new(Domain::for_address(place), Type::DGRAM, Some(Protocol::UDP))?;
    // Smaller buffers work too, only not as well.
    _ = socket.set_recv_buffer_size(BUFFER);
    _ = socket.set_send_buffer_size(BUFFER);
    socket.bind(&place.into())?;
    let socket: UdpSocket = socket.into();
    // So that the thread notices when nobody needs it anymore.
    socket.set_read_timeout(Some(Duration::from_millis(500)))?;
    Ok((socket.local_addr()?, socket))
}

impl Sockets {
    /// `arrived` hears of every packet, from where and to which address of this device, until it says `false`. It is
    /// called on a thread for each address, and must not wait.
    pub fn open(
        only: Option<&[IpAddr]>,
        arrived: impl Fn(SocketAddr, SocketAddr, Box<[u8]>) -> bool + Clone + Send + 'static,
    ) -> Self {
        let addresses: Vec<IpAddr> = match only {
            Some(only) => only.to_vec(),
            None => {
                let all = if_addrs::get_if_addrs().unwrap_or_default();
                all.iter().map(|interface| interface.ip()).filter(is_useful).take(MOST).collect()
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let mut all = HashMap::new();
        for address in addresses {
            let opened = open(address).and_then(|(place, socket)| Ok((place, socket.try_clone()?, socket)));
            match opened {
                Ok((place, reading, socket)) => {
                    let (arrived, stop) = (arrived.clone(), stop.clone());
                    std::thread::spawn(move || read(&reading, place, &arrived, &stop));
                    all.insert(place, socket);
                }
                Err(error) => tracing::debug!("{address} cannot be used for calls: {error}"),
            }
        }
        Self { all, stop }
    }

    pub fn places(&self) -> Vec<SocketAddr> {
        self.all.keys().copied().collect()
    }

    pub fn send(&self, from: SocketAddr, to: SocketAddr, data: &[u8]) {
        // What does not get out counts as lost, as it does everywhere else on the way.
        if let Some(socket) = self.all.get(&from)
            && let Err(error) = socket.send_to(data, to)
        {
            tracing::trace!("Nothing goes from {from} to {to}: {error}");
        }
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

fn read(
    socket: &UdpSocket,
    to: SocketAddr,
    arrived: &impl Fn(SocketAddr, SocketAddr, Box<[u8]>) -> bool,
    stop: &AtomicBool,
) {
    let mut buffer = [0; 2048];
    while !stop.load(Relaxed) {
        match socket.recv_from(&mut buffer) {
            Ok((size, from)) => {
                if !arrived(from, to, buffer[..size].into()) {
                    return;
                }
            }
            // On Windows, this is how one hears that an earlier packet found nobody.
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset | ErrorKind::Interrupted
                ) => {}
            Err(error) => {
                tracing::debug!("Nothing arrives at {to} any more: {error}");
                return;
            }
        }
    }
}
