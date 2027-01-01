//! Joins a Thread network through an antenna and says what it sees, without sending anything to a device. Only who is in
//! the whole network is asked.
//!
//!     cargo run -p hub-thread --example look -- <port> <file with the dataset in hexadecimal> [seconds] [addresses to ping]
//!
//! What the node has to remember is kept next to the dataset.

use std::{
    env, fs,
    net::Ipv6Addr,
    path::PathBuf,
    time::{Duration, Instant},
};

use hub_thread::{Join, Network, Port, Role, SPEED, Saved, State};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let given: Vec<String> = env::args().skip(1).collect();
    let [port, file, rest @ ..] = given.as_slice() else {
        return Err("Usage: look <port> <file with the dataset>".into());
    };
    let seconds = rest.first().map_or(Ok(60), |text| text.parse())?;
    let hex: Vec<u8> = fs::read(file)?.into_iter().filter(u8::is_ascii_hexdigit).collect();
    let dataset = hex.chunks(2).map(|two| u8::from_str_radix(std::str::from_utf8(two)?, 16).map_err(Into::into));
    let dataset = dataset.collect::<Result<_, Box<dyn std::error::Error>>>()?;
    let memory = PathBuf::from(file).with_extension("saved");
    let saved: Saved = fs::read(&memory).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let keep = Box::new(move |saved: &Saved| {
        if let Err(error) = serde_json::to_vec(saved).map_err(Into::into).and_then(|text| fs::write(&memory, text)) {
            eprintln!("Nothing is remembered: {error}");
        }
    });

    let start = Instant::now();
    let network = Network::join(Port::open(port, SPEED)?, Join { dataset, saved, keep }).await?;
    println!("{:>6.1} s  The antenna answers", start.elapsed().as_secs_f32());
    let mut state = network.state();
    let lookout = network.lookout();
    lookout.look(Duration::from_secs(seconds));
    let to_ping = rest.iter().skip(1).map(|text| text.parse()).collect::<Result<Vec<Ipv6Addr>, _>>()?;
    let mut before = State::default();
    let end = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(end);
    loop {
        tokio::select! {
            () = &mut end => break,
            changed = state.changed() => if changed.is_err() { return Err("The antenna is gone".into()) },
        }
        let now = state.borrow_and_update().clone();
        let at = start.elapsed().as_secs_f32();
        if now.role != before.role {
            println!(
                "{at:>6.1} s  {:?} in {} on channel {}, partition {}",
                now.role, now.name, now.channel, now.partition
            );
        }
        for host in now.hosts.iter().filter(|host| !before.hosts.iter().any(|known| known.name == host.name)) {
            println!(
                "{at:>6.1} s  {} has registered with {} services at {:?}",
                host.name,
                host.services.len(),
                host.addresses
            );
        }
        before = now;
    }
    for to in to_ping {
        println!("\n{to} answers a ping: {:?}", network.pinger().ping(to, Duration::from_secs(5)).await);
    }
    if before.role != Role::Off {
        println!("\nNeighbors");
        for one in &before.neighbors {
            let kind = if one.is_awake { "awake" } else { "sleeps" };
            println!(
                "  {:016x}  {:04x}  {:?} dBm, quality {}, {kind}, heard {} s ago, {} % lost",
                one.radio_address, one.short_address, one.signal, one.quality, one.age, one.lost_messages
            );
        }
        println!("Routers");
        for one in &before.routers {
            println!(
                "  {:2}  {:016x}  cost {}, through {}, quality {} in and {} out",
                one.number, one.radio_address, one.cost, one.through, one.quality_in, one.quality_out
            );
        }
        println!("Hosts");
        for host in &before.hosts {
            let services: Vec<_> =
                host.services.iter().map(|one| format!("{}.{}:{}", one.name, one.kind, one.port)).collect();
            println!("  {}  {:?}  {}", host.name, host.addresses, services.join(", "));
        }
        println!("{:?}", before.traffic);
        let mesh = lookout.mesh().borrow().clone();
        println!("The whole network after {} rounds", mesh.rounds);
        for one in &mesh.members {
            let (who, out) = (one.radio_address.unwrap_or(0), if one.leads_out { ", leads out" } else { "" });
            println!("  {who:016x}  {:04x}  {:?}, {:?} {:?}{out}", one.short_address, one.kind, one.maker, one.product);
            for link in &one.links {
                println!(
                    "      {:04x}  quality {:?}, {:?} dBm, lost {:?} % and {:?} %",
                    link.to, link.quality, link.signal, link.lost_frames, link.lost_messages
                );
            }
        }
    }
    network.stop().await;
    println!("Left the network");
    Ok(())
}
