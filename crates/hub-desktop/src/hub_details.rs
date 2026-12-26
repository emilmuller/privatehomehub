use hub_client::Hub;
use hub_ui::DetailRows;

/// Which hub it is, and how the connection to it is protected, for people who want to know exactly.
pub fn hub_details(hub: &Hub) -> DetailRows {
    let address = hub.address().unwrap_or_else(|| "Remote connection over the internet".into());
    DetailRows::new()
        .lines("Address", [address])
        .lines("Identity", [hub.key().short()])
        .lines("Version", [hub.info().version.clone()])
        .lines("Connection", ["TLS 1.3, X25519 with ML-KEM-768"])
        .lines("Password", ["OPAQUE. The hub never sees your password."])
        .lines("This device", ["Signs every request with its own P-256 key."])
}
