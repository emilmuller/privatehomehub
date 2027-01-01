use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use iroh::{
    Endpoint, Watcher,
    endpoint::{BindOpts, PortmapperConfig, QuicTransportConfig},
    tls::CaTlsConfig,
};

use tokio::sync::watch;

use crate::{Reach, ReachError, Relays, builder, mode};

/// An endpoint that was closed a moment ago lets go of its port only when everything that used it is done.
const TRIES: usize = 6;
const BETWEEN_TRIES: Duration = Duration::from_millis(50);

/// How long an endpoint can still be found through the relays that it had before. Whoever is connected hears within this
/// time where it is now.
const MOVES_WITHIN: Duration = Duration::from_secs(60);

/// A relay that takes longer is of no use to anybody.
const RESPONDS_WITHIN: Duration = Duration::from_secs(10);

/// Opens an endpoint. `secret` is what others know it by, so it has to stay the same for them to find it again.
pub async fn bind(
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Endpoint, ReachError> {
    let endpoint = bind_somewhere(secret, reach, protocol, transport).await?;
    if let Reach::Internet { relays, .. } = reach {
        tokio::spawn(follow(endpoint.clone(), relays.changes(), MOVES_WITHIN));
    }
    Ok(endpoint)
}

/// Goes to other relays when somebody chooses them, for as long as the endpoint is open.
async fn follow(endpoint: Endpoint, mut chosen: watch::Receiver<Relays>, moves_within: Duration) {
    let relays = |chosen: &Relays| match mode(chosen) {
        Ok(mode) => mode.relay_map().relays::<Vec<_>>(),
        Err(error) => {
            tracing::warn!(%error, "the address of a relay is not valid");
            Vec::new()
        }
    };
    let mut had = relays(&chosen.borrow());
    let closed = endpoint.closed();
    tokio::pin!(closed);
    loop {
        tokio::select! {
            Ok(()) = chosen.changed() => {}
            _ = &mut closed => return,
            else => return,
        }
        let now = relays(&chosen.borrow_and_update());
        if now.is_empty() {
            continue;
        }
        for relay in &now {
            endpoint.insert_relay(relay.url.clone(), relay.clone()).await;
        }
        tokio::select! {
            () = tokio::time::sleep(moves_within) => {}
            _ = &mut closed => return,
        }
        for relay in had.iter().filter(|had| now.iter().all(|now| now.url != had.url)) {
            endpoint.remove_relay(&relay.url).await;
        }
        had = now;
    }
}

/// Calls `moved` whenever others have to look for this endpoint somewhere else, until it is closed.
pub async fn tell_moves(endpoint: Endpoint, reach: Reach, moved: impl Fn()) {
    let mut address = endpoint.watch_addr();
    // Without relays that somebody chooses, this never says anything.
    let mut chosen = match &reach {
        Reach::Internet { relays, .. } => relays.clone(),
        Reach::ThisComputer { .. } => Relays::default().into(),
    }
    .changes();
    let closed = endpoint.closed();
    tokio::pin!(closed);
    loop {
        tokio::select! {
            Ok(_) = address.updated() => moved(),
            Ok(()) = chosen.changed() => moved(),
            _ = &mut closed => return,
            else => return,
        }
    }
}

/// Whether this is the address of a relay that lets us in. It is tried the way that hubs and devices use it.
pub async fn is_relay(address: &str) -> bool {
    let mut secret = [0; 32];
    hub_primitives::random(&mut secret);
    let reach = Reach::Internet { relays: Relays::Own(vec![address.into()]).into(), port: 0 };
    let Ok(builder) = builder(&secret, &reach, b"", QuicTransportConfig::builder().build()) else { return false };
    let builder = builder.clear_ip_transports().ca_tls_config(CaTlsConfig::system());
    let Ok(endpoint) = builder.portmapper_config(PortmapperConfig::Disabled).bind().await else { return false };
    let is_there = tokio::time::timeout(RESPONDS_WITHIN, endpoint.online()).await.is_ok();
    endpoint.close().await;
    is_there
}

async fn bind_somewhere(
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Endpoint, ReachError> {
    let (Reach::Internet { port, .. } | Reach::ThisComputer { port }) = *reach;
    for _ in 0..if port == 0 { 0 } else { TRIES } {
        match bind_to(port, secret, reach, protocol, transport.clone()).await {
            Ok(endpoint) => return Ok(endpoint),
            Err(error) => tracing::debug!(%error, port, "the port is not free"),
        }
        tokio::time::sleep(BETWEEN_TRIES).await;
    }
    // Something else uses the port. Any other works as well.
    bind_to(0, secret, reach, protocol, transport).await
}

async fn bind_to(
    port: u16,
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Endpoint, ReachError> {
    let builder = builder(secret, reach, protocol, transport)?.clear_ip_transports();
    let builder = match reach {
        Reach::ThisComputer { .. } => {
            builder.portmapper_config(PortmapperConfig::Disabled).bind_addr((Ipv4Addr::LOCALHOST, port))
        }
        Reach::Internet { .. } => {
            // Whoever runs a relay with a certificate of their own makes the computer trust that.
            let builder = builder.ca_tls_config(CaTlsConfig::system()).bind_addr((Ipv4Addr::UNSPECIFIED, port));
            // Not every home has IPv6.
            let if_possible = BindOpts::default().set_is_required(false);
            builder.and_then(|builder| builder.bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), if_possible))
        }
    };
    builder.map_err(ReachError::new)?.bind().await.map_err(ReachError::new)
}

#[cfg(test)]
mod tests {
    use hub_protocol::Place;
    use iroh_relay::server::{RelayConfig, Server, ServerConfig};
    use tokio::time::timeout;

    use super::*;
    use crate::{Chosen, address};

    const PROTOCOL: &[u8] = b"test";
    const PATIENCE: Duration = Duration::from_secs(20);

    /// A relay on this computer, which needs no certificate for that.
    async fn relay() -> (Server, String) {
        let mut config = ServerConfig::default();
        config.relay = Some(RelayConfig::new((Ipv4Addr::LOCALHOST, 0)));
        let relay = Server::spawn(config).await.unwrap();
        let address = format!("http://{}/", relay.http_addr().unwrap());
        (relay, address)
    }

    /// One that can only be found through its relays.
    async fn endpoint(secret: u8, relays: &Chosen) -> (Endpoint, Reach) {
        let reach = Reach::Internet { relays: relays.clone(), port: 0 };
        let transport = QuicTransportConfig::builder().build();
        let builder = builder(&[secret; 32], &reach, PROTOCOL, transport).unwrap();
        let endpoint = builder.clear_ip_transports().ca_tls_config(CaTlsConfig::system()).bind().await.unwrap();
        (endpoint, reach)
    }

    async fn finds(to: &Endpoint, relay: &str) -> bool {
        let (device, _) = endpoint(9, &Relays::Own(vec![relay.into()]).into()).await;
        let there = Place { endpoint: *to.id().as_bytes(), relays: vec![relay.into()], addresses: Vec::new() };
        let place = address(&there).unwrap();
        let found = timeout(Duration::from_secs(4), device.connect(place, PROTOCOL)).await.is_ok_and(|way| way.is_ok());
        device.close().await;
        found
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hub_goes_to_another_relay_while_it_runs() {
        let ((_first, old), (_second, new)) = (relay().await, relay().await);
        let chosen: Chosen = Relays::Own(vec![old.clone()]).into();
        let (hub, reach) = endpoint(7, &chosen).await;
        tokio::spawn(follow(hub.clone(), chosen.changes(), Duration::from_secs(3)));
        let (moves, mut moved) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(tell_moves(hub.clone(), reach.clone(), move || _ = moves.send(())));
        let door = hub.clone();
        tokio::spawn(async move {
            while let Some(guest) = door.accept().await {
                tokio::spawn(async move { guest.await.unwrap().closed().await });
            }
        });
        timeout(PATIENCE, hub.online()).await.unwrap();
        assert!(finds(&hub, &old).await && !finds(&hub, &new).await);
        while moved.try_recv().is_ok() {}

        chosen.choose(Relays::Own(vec![new.clone()]));
        timeout(PATIENCE, moved.recv()).await.unwrap().unwrap();
        assert!(reach.place(&hub).relays.contains(&new), "others hear where it is now");
        let there = async { while !finds(&hub, &new).await {} };
        timeout(PATIENCE, there).await.unwrap();
        // It leaves the old one a minute after somebody last came through that, but doesn't send anybody there any more.
        let gone = async {
            while reach.place(&hub).relays != [new.clone()] {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(PATIENCE, gone).await.unwrap();
        assert!(finds(&hub, &new).await);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_relay_is_taken_for_one() {
        let (relay, address) = relay().await;
        assert!(is_relay(&address).await);
        assert!(!is_relay("not an address").await);
        relay.shutdown().await.unwrap();
        assert!(!is_relay(&address).await);
    }
}
