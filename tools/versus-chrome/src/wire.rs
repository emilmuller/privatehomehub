//! The bad network between two sides that are real programs.
//!
//! It has a door for each side and passes on what comes in through it. It says the numbers of the doors first, then it is
//! told where the sides are: `0 10.0.0.1:5000`. The first packet begins the forecast.

use std::{
    io::BufRead,
    net::{SocketAddr, UdpSocket},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use hub_call::pretend::{Network, Packet};

use crate::weather::{self, Forecast};

enum Came {
    /// From which side.
    Packet(usize, Vec<u8>),
    Is(usize, SocketAddr),
    Begin,
}

pub fn run(forecast: Forecast) {
    let doors = [0, 1].map(|_| UdpSocket::bind("0.0.0.0:0").expect("there is a free port"));
    let ports = [0, 1].map(|n: usize| doors[n].local_addr().expect("it has one").port());
    println!("{} {}", ports[0], ports[1]);
    let (come, came) = mpsc::channel();
    for (side, door) in doors.iter().enumerate() {
        let (door, come) = (door.try_clone().expect("a second handle"), come.clone());
        thread::spawn(move || {
            let mut packet = [0; 2000];
            // An error only says that somebody else is gone.
            loop {
                if let Ok((size, _)) = door.recv_from(&mut packet) {
                    _ = come.send(Came::Packet(side, packet[..size].to_vec()));
                }
            }
        });
    }
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            _ = match line.split_once(' ') {
                Some((side, at)) => come.send(Came::Is(side.parse().expect("0 or 1"), at.parse().expect("an address"))),
                None => come.send(Came::Begin),
            };
        }
        std::process::exit(0);
    });

    let mut sides: [Option<SocketAddr>; 2] = [None, None];
    let mut begun = None;
    let first = weather::at(forecast, Duration::ZERO);
    // By where it goes.
    let mut networks = [Network::new(first, 1), Network::new(first, 2)];
    loop {
        let now = Instant::now();
        let since = begun.map_or(Duration::ZERO, |begun| now - begun);
        for (to, network) in networks.iter_mut().enumerate() {
            network.weather = weather::at(forecast, since);
            while let Some(packet) = network.receive(now) {
                if let Some(at) = sides[to] {
                    // What comes from the other side comes out of the door that stands for it.
                    _ = doors[to].send_to(&packet.data, at);
                }
            }
        }
        let next = networks.iter().filter_map(Network::next).min();
        let wait = next.map_or(Duration::from_millis(100), |at| at.saturating_duration_since(Instant::now()));
        match came.recv_timeout(wait) {
            Ok(Came::Packet(side, data)) => {
                let nowhere = SocketAddr::from(([0, 0, 0, 0], 0));
                networks[1 - side].send(Instant::now(), Packet { from: nowhere, to: nowhere, data });
            }
            Ok(Came::Is(side, at)) => sides[side] = Some(at),
            Ok(Came::Begin) => begun = Some(Instant::now()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
