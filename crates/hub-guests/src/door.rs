//! The connection to a relay, where guests knock. The hub calls out to it, so nobody has to change their router.

use std::time::Duration;

use futures::{SinkExt, StreamExt, stream::FuturesUnordered};
use iroh::{EndpointId, RelayUrl, SecretKey, dns::DnsResolver};
use iroh_relay::{
    client::{Client, ClientBuilder},
    protos::relay::{ClientToRelayMsg, Datagrams, RelayToClientMsg},
    tls::{CaTlsConfig, default_provider},
};
use tokio::{
    sync::mpsc::UnboundedReceiver,
    time::{Instant, sleep, timeout, timeout_at},
};

/// A relay that does not answer in this time is not there.
const PATIENCE: Duration = Duration::from_secs(10);
/// Relays say something more often than this.
const SILENCE: Duration = Duration::from_secs(60);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);

pub type Packet = ([u8; 32], Vec<u8>);

async fn connect(relay: &str, secret: SecretKey) -> Result<Client, String> {
    let url: RelayUrl = relay.parse().map_err(|error| format!("{error}"))?;
    let tls = CaTlsConfig::system().client_config(default_provider()).map_err(|error| error.to_string())?;
    let builder = ClientBuilder::new(url, secret, DnsResolver::new()).tls_client_config(tls);
    match timeout(PATIENCE, builder.connect()).await {
        Ok(connected) => connected.map_err(|error| error.to_string()),
        Err(_) => Err("it does not answer".into()),
    }
}

/// The relay that answers first, which is a near one that works.
pub async fn nearest(relays: &[String]) -> Option<String> {
    let mut tries: FuturesUnordered<_> = relays
        .iter()
        .map(async |relay| {
            // Under another name, because a relay only talks to one of the same name.
            let connected = connect(relay, SecretKey::generate()).await;
            connected
                .inspect_err(|error| tracing::debug!(relay, error, "a relay cannot be reached"))
                .is_ok()
                .then(|| relay.clone())
        })
        .collect();
    while let Some(answered) = tries.next().await {
        if answered.is_some() {
            return answered;
        }
    }
    None
}

/// Stays connected to a relay until this is dropped. `heard` gets every packet and from whom it is.
pub async fn stay(
    relay: &str,
    secret: [u8; 32],
    mut to_say: UnboundedReceiver<Packet>,
    heard: impl Fn([u8; 32], &[u8]),
) {
    let secret = SecretKey::from_bytes(&secret);
    let mut pause = Duration::from_secs(1);
    loop {
        match connect(relay, secret.clone()).await {
            Ok(client) => {
                tracing::debug!(relay, "guests can reach this hub");
                let since = Instant::now();
                let reason = serve(client, &mut to_say, &heard).await;
                let Some(reason) = reason else { return };
                tracing::debug!(relay, reason, "the connection to a relay ended");
                if since.elapsed() > LONGEST_PAUSE {
                    pause = Duration::from_secs(1);
                }
            }
            Err(error) => tracing::warn!(relay, error, "guests cannot reach this hub, because its relay is away"),
        }
        sleep(pause).await;
        pause = (pause * 2).min(LONGEST_PAUSE);
        // What somebody was to be told before is said again anyway.
        while to_say.try_recv().is_ok() {}
    }
}

/// Returns why the connection ended, or `None` if nobody needs it any more.
async fn serve(
    client: Client,
    to_say: &mut UnboundedReceiver<Packet>,
    heard: &impl Fn([u8; 32], &[u8]),
) -> Option<String> {
    let (mut from_relay, mut to_relay) = client.split();
    let mut until = Instant::now() + SILENCE;
    loop {
        let answer = tokio::select! {
            said = to_say.recv() => {
                let (to, packet) = said?;
                let Ok(dst_endpoint_id) = EndpointId::from_bytes(&to) else { continue };
                Some(ClientToRelayMsg::Datagrams { dst_endpoint_id, datagrams: Datagrams::from(packet) })
            }
            came = timeout_at(until, from_relay.next()) => {
                until = Instant::now() + SILENCE;
                match came {
                    Err(_) => return Some("it says nothing any more".into()),
                    Ok(None) => return Some("it hung up".into()),
                    Ok(Some(Err(error))) => return Some(error.to_string()),
                    Ok(Some(Ok(RelayToClientMsg::Datagrams { remote_endpoint_id, mut datagrams }))) => {
                        while !datagrams.contents.is_empty() {
                            heard(*remote_endpoint_id.as_bytes(), &datagrams.take_segments(1).contents);
                        }
                        None
                    }
                    Ok(Some(Ok(RelayToClientMsg::Ping(data)))) => Some(ClientToRelayMsg::Pong(data)),
                    Ok(Some(Ok(RelayToClientMsg::Restarting { .. }))) => return Some("it starts again".into()),
                    Ok(Some(Ok(_))) => None,
                }
            }
        };
        if let Some(answer) = answer
            && let Err(error) = to_relay.send(answer).await
        {
            return Some(error.to_string());
        }
    }
}
