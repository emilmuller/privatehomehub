//! What the wiki says about somebody. A page is about them when it has their name.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, div, px};
use hub_app::seen_by_icon;
use hub_client::protocol::{Audience, wiki::WikiCard};
use hub_ui::{ActiveStyle, Icon, Reachable, StyledText};
use hub_wiki_ui::show_wiki_page;

use super::first_name;

/// The pages about them, to open with a click: the one of the family, those of their groups, and what whoever looks
/// keeps to themselves.
pub fn pages(name: &str, wiki: Option<&Vec<WikiCard>>, cx: &App) -> Option<AnyElement> {
    let style = cx.style();
    let name = name.trim().to_lowercase();
    let is_about = |card: &&WikiCard| {
        let page = card.name.trim().to_lowercase();
        page == name || page == first_name(&name)
    };
    let pages = wiki?.iter().filter(is_about).map(|card| {
        let (of, id) = (card.of, card.id);
        let front = if of == Audience::Home { Icon::Book } else { seen_by_icon(of) };
        let about = if card.about.is_empty() { card.name.clone() } else { card.about.clone() };
        div()
            .id(ElementId::Uuid(id))
            .role(gpui_kit::Role::Button)
            .aria_label(format!("Open {} in the wiki", card.name))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(8.))
            .py(px(7.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .active(|this| this.bg(style.colors.subtle_pressed))
            .reachable(cx)
            .on_click(move |_, _, cx| show_wiki_page(of, id, cx))
            .child(front.size(px(18.)).text_color(style.colors.accent_text))
            .child(div().flex_1().min_w_0().text_body(&style).child(about))
            .child(Icon::ChevronRight.size(px(14.)).text_color(style.colors.text_tertiary))
    });
    let pages: Vec<_> = pages.collect();
    (!pages.is_empty()).then(|| div().flex().flex_col().children(pages).into_any_element())
}
