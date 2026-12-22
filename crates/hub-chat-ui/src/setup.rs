//! Choosing the AI of the home. Only the person who runs the hub can do that.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Window, div, px};
use hub_app::Account;
use hub_client::protocol::Role;
use hub_ui::{ActiveStyle, Light, StyledText};

pub struct Setup {}

impl Setup {
    pub fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {}
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let owner = cx.global::<Account>().me.role == Role::Owner;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .child(Light::new("setup", px(56.)))
            .child(div().text_title(&style).child(if owner { "Choose your AI" } else { "No AI yet" }))
    }
}
