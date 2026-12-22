use gpui_kit::prelude::*;
use gpui_kit::{App, div, px};
use hub_client::Hub;
use hub_ui::{ActiveStyle, details_row};

/// The facts about a hub, for whoever wants to know exactly.
pub fn hub_details(hub: &Hub, cx: &App) -> impl IntoElement {
    let style = cx.style();
    let row = |label: &'static str, value: String, mono| details_row(label, value, mono, &style);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(row("Address", hub.address().to_owned(), true))
        .child(row("Identity", hub.key().short(), true))
        .child(row("Version", hub.info().version.clone(), true))
        .child(row("Connection", "TLS 1.3, X25519 with ML-KEM-768".into(), false))
        .child(row("Password", "OPAQUE. The hub never sees it.".into(), false))
        .child(row("This device", "Signs every request with its own P-256 key.".into(), false))
}
