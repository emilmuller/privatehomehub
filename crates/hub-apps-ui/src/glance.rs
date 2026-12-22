//! What Home shows of the connected apps.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Window, div, px};
use hub_app::Loaded;
use hub_client::protocol::apps::ConnectedApps;
use hub_ui::{ActiveStyle, StyledText};

use crate::look::tile;

pub struct Glance {
    connected: Loaded<ConnectedApps>,
}

impl Glance {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["apps"],
            |this: &mut Self| &mut this.connected,
            |session| async move { session.connected_apps().await },
        );
        Self { connected: Loaded::Loading }
    }
}

impl Render for Glance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        self.connected.show(cx, |connected| {
            let words = match connected.apps.as_slice() {
                [] => "Use your hub from the apps you already like".to_owned(),
                [only] => only.name.clone(),
                [first, second] => format!("{} and {}", first.name, second.name),
                [first, others @ ..] => format!("{} and {} others", first.name, others.len()),
            };
            let tiles = connected.apps.iter().take(5).map(|app| tile(&app.name, px(36.), cx)).collect::<Vec<_>>();
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .when(!tiles.is_empty(), |this| this.child(div().flex().gap(px(8.)).children(tiles)))
                .child(div().text_caption(&style).truncate().child(words))
                .into_any_element()
        })
    }
}
