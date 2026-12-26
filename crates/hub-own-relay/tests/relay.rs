//! Two endpoints that can only meet at a relay of ours, and somebody who doesn't know its secret.

use std::{net::Ipv4Addr, path::Path, time::Duration};

use hub_own_relay::{Listen, Relay, Setup, known_address};
use iroh::{
    Endpoint, EndpointAddr, RelayMap, RelayMode, RelayUrl,
    endpoint::{QuicTransportConfig, presets::Minimal},
    tls::CaTlsConfig,
};
use rustls_pki_types::CertificateDer;
use tokio::time::timeout;

const PROTOCOL: &[u8] = b"test";
const SECRET: &str = "a-secret-of-this-home";
const PATIENCE: Duration = Duration::from_secs(20);

/// Starts one that has a certificate already, which only those believe who are told about it.
async fn relay(data: &Path) -> (Relay, CertificateDer<'static>) {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
    let certificate = serde_json::json!({
        "host": "127.0.0.1",
        "made": jiff::Timestamp::now(),
        "chain": made.cert.pem(),
        "key": made.signing_key.serialize_pem(),
    });
    let kept = serde_json::json!({ "secret": "another-one-from-before", "account": null, "certificate": certificate });
    std::fs::write(data.join("relay.json"), kept.to_string()).unwrap();
    let free = (Ipv4Addr::LOCALHOST, 0).into();
    let setup = Setup {
        host: "127.0.0.1".into(),
        secret: Some(SECRET.into()),
        data: data.into(),
        listen: Listen { web: free, plain: free, mirror: free },
        // Nobody is there, and nobody needs to be.
        certificates_from: "https://127.0.0.1:9/".into(),
    };
    (Relay::start(setup).await.unwrap(), made.cert.der().clone())
}

/// One that has no other way to anybody.
async fn endpoint(relay: &str, certificate: &CertificateDer<'static>) -> Endpoint {
    let relay: RelayUrl = relay.parse().unwrap();
    Endpoint::builder(Minimal)
        .clear_ip_transports()
        .relay_mode(RelayMode::Custom(RelayMap::from(relay)))
        .ca_tls_config(CaTlsConfig::custom_roots([certificate.clone()]))
        .transport_config(QuicTransportConfig::builder().build())
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_that_know_its_address_find_each_other() {
    let data = tempfile::tempdir().unwrap();
    let (relay, certificate) = relay(data.path()).await;
    let address = relay.address().to_owned();
    assert!(address.starts_with("https://127.0.0.1:") && address.ends_with(&format!("/{SECRET}/")), "{address}");
    assert_eq!(known_address(data.path()).unwrap(), Some(format!("https://127.0.0.1/{SECRET}/")));

    let (hub, device) = (endpoint(&address, &certificate).await, endpoint(&address, &certificate).await);
    timeout(PATIENCE, hub.online()).await.expect("the hub is known at the relay");
    let to = EndpointAddr::new(hub.id()).with_relay_url(address.parse().unwrap());
    let hears = tokio::spawn(async move {
        let connection = hub.accept().await.unwrap().await.unwrap();
        let (mut answer, mut question) = connection.accept_bi().await.unwrap();
        let asked = question.read_to_end(1 << 20).await.unwrap();
        answer.write_all(&asked).await.unwrap();
        answer.finish().unwrap();
        connection.closed().await;
    });
    let connection = timeout(PATIENCE, device.connect(to, PROTOCOL)).await.expect("there is a way").unwrap();
    let (mut question, mut answer) = connection.open_bi().await.unwrap();
    let picture = vec![7; 1 << 20];
    question.write_all(&picture).await.unwrap();
    question.finish().unwrap();
    assert_eq!(answer.read_to_end(1 << 20).await.unwrap(), picture);
    connection.close(0_u8.into(), b"done");
    hears.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_secret_nothing_is_there() {
    let data = tempfile::tempdir().unwrap();
    let (relay, certificate) = relay(data.path()).await;
    let certificate = reqwest::Certificate::from_der(&certificate).unwrap();
    let web = reqwest::Client::builder().tls_certs_only([certificate]).build().unwrap();
    let address = relay.address();
    let server = address.strip_suffix(&format!("{SECRET}/")).unwrap();
    let status = async |place: String| web.get(place).send().await.unwrap().status().as_u16();
    assert_eq!(status(format!("{address}ping")).await, 200);
    // It wants more than a page of somebody who knows it.
    assert_eq!(status(format!("{address}relay")).await, 400);
    for place in
        ["", "relay", "ping", "another-one-from-before/ping", "a-secret-of-this-hom/ping", "a-secret-of-this-homeping"]
    {
        assert_eq!(status(format!("{server}{place}")).await, 404, "{place}");
    }
}

#[test]
fn a_secret_that_somebody_could_guess_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let start = |secret: &str| {
        let free = (Ipv4Addr::LOCALHOST, 0).into();
        let listen = Listen { web: free, plain: free, mirror: free };
        let (secret, data) = (Some(secret.to_owned()), data.path().to_owned());
        let setup = Setup { host: "203.0.113.5".into(), secret, data, listen, certificates_from: String::new() };
        tokio::runtime::Runtime::new().unwrap().block_on(Relay::start(setup)).err().map(|error| error.to_string())
    };
    for secret in ["", "short", "with/a/path/in/the/middle"] {
        assert!(start(secret).is_some_and(|error| error.contains("at least 16")), "{secret}");
    }
}
