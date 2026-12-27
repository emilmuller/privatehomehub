use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, FontWeight, Hsla, Pixels, SharedString, Window, div, linear_color_stop,
    linear_gradient, px, rgb, white,
};
use hub_client::protocol::accounts::Service;
use hub_ui::{ActiveStyle, Button, Icon, Reachable as _, StyledText, colors_of, pt};

use crate::OTHER;

/// A service as a rounded tile in its colour. The hub draws no logos of others.
pub fn service_tile(service: &Service, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let two = |light: u32, deep: u32| -> (Hsla, Hsla) { (rgb(light).into(), rgb(deep).into()) };
    let (light, deep) = match service.id.as_str() {
        "icloud" => two(0x6cc4f5, 0x2a7de1),
        "google" => two(0x6aa6ff, 0x2f6fe4),
        "microsoft" => two(0x3fa9f0, 0x0f5fb8),
        "fastmail" => two(0x5b7fd6, 0x2b3f8f),
        "yahoo" => two(0x9a5bf0, 0x5b1fc0),
        "zoho" => two(0xf4a340, 0xd9622b),
        "chatgpt" => two(0x4a4d55, 0x17181c),
        _ => colors_of(&service.name),
    };
    let mark = match service.id.as_str() {
        "icloud" => Icon::Cloud.size(size * 0.54).plain().text_color(white()).into_any_element(),
        OTHER => Icon::Server.size(size * 0.48).plain().text_color(white()).into_any_element(),
        _ => {
            let letter = service.name.chars().take(1).collect::<String>();
            div().text_as_sign(0.48, size).child(letter).into_any_element()
        }
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.26)
        .bg(linear_gradient(150., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
        .shadow(vec![BoxShadow::new(px(0.), px(1.), white().opacity(0.35)).inset()])
        .font_family(cx.style().text_font.clone())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(white())
        .child(mark)
}

/// All services next to each other, to choose the one somebody has.
pub fn service_tiles(
    services: &[Service],
    on_pick: impl Fn(&Service, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let on_pick = Rc::new(on_pick);
    let tiles = services.iter().cloned().map(|service| {
        let name = if service.id == OTHER { "Other".to_owned() } else { service.name.clone() };
        let on_pick = on_pick.clone();
        div()
            .id(SharedString::from(service.id.clone()))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .w(px(62.))
            .py(px(8.))
            .rounded(style.metrics.card_radius)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .active(|this| this.opacity(0.8))
            .child(service_tile(&service, px(40.), cx))
            .child(div().text_caption(&style).child(name))
            .as_button(name.clone(), cx)
            .on_click(move |_, window, cx| on_pick(&service, window, cx))
    });
    div().flex().justify_between().children(tiles.collect::<Vec<_>>()).into_any_element()
}

/// A service with a title, and a line about what is going on.
pub fn service_head(
    service: &Service,
    title: impl Into<SharedString>,
    caption: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(service_tile(service, px(44.), cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).text_as_large_as(pt(16.)).truncate().child(title.into()))
                .child(div().text_caption(&style).child(caption.into())),
        )
        .into_any_element()
}

/// What to know about a service first, and the page where to get what it wants.
pub fn help(about: String, steps: Vec<String>, link: Option<String>, cx: &App) -> AnyElement {
    let style = cx.style();
    let is_many = steps.len() > 1;
    let open = link.map(|link| {
        Button::new("open-page", format!("Open {}", host(&link)))
            .icon(Icon::Globe)
            .on_click(move |_, _, cx| cx.open_url(&link))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(14.))
        .rounded(style.metrics.card_radius)
        .bg(style.colors.subtle_hover)
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(Icon::Key.size(px(16.)).text_color(style.colors.accent_text))
                .child(div().flex_1().min_w_0().text_body(&style).child(about)),
        )
        .children(steps.into_iter().enumerate().map(|(index, step)| {
            let number = is_many.then(|| div().flex_none().w(px(14.)).child(format!("{}.", index + 1)));
            let step = div().flex_1().min_w_0().child(step);
            div().flex().gap(px(8.)).pl(px(26.)).text_body(&style).children(number).child(step)
        }))
        .children(open.map(|open| div().flex().pl(px(26.)).child(open)))
        .into_any_element()
}

/// Such as `account.apple.com`.
fn host(link: &str) -> String {
    link.split("://").last().and_then(|rest| rest.split('/').next()).unwrap_or(link).to_owned()
}
