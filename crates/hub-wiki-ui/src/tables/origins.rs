//! Where the values of a row are from.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded};
use hub_client::protocol::{Audience, tables::RowOrigin};
use hub_ui::{ActiveStyle, Icon, StyledText, close_dialog, section};
use hub_views::wiki_sources::{origin, short};
use jiff::tz::TimeZone;

use super::table::TablePage;
use crate::{reading::Leads, source};

/// Reads them from the hub. They stay as they were when somebody has opened the row.
pub fn load<V: 'static>(
    (of, table, key): (Audience, String, Vec<String>),
    place: impl Fn(&mut V) -> &mut Loaded<Vec<RowOrigin>> + Clone + 'static,
    cx: &mut Context<V>,
) {
    Loaded::follow(cx, &[], place, move |session| {
        let (table, key) = (table.clone(), key.clone());
        async move { session.row_origins(of, &table, &key).await }
    });
}

/// A list of them below the fields of the row. `None` if nobody knows.
pub fn list(origins: &[RowOrigin], of: Audience, page: &Entity<TablePage>, cx: &App) -> Option<Div> {
    let rows = origins.iter().enumerate().map(|(at, origin)| row(at, origin, of, page, cx)).collect::<Vec<_>>();
    (!rows.is_empty()).then(|| section("Sources", "", cx).child(div().mx(px(-10.)).children(rows)))
}

fn row(at: usize, from: &RowOrigin, of: Audience, page: &Entity<TablePage>, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (first, second) = origin(from, Some(cx.global::<Account>().me.person.id), &TimeZone::system());
    let icon = match &from.source {
        Some(source) => source::icon(source),
        None if from.by_assistant => Icon::Assistant,
        None => Icon::Person,
    };
    // The words of a memo are its title already.
    let has_quote = !from.quote.is_empty() && from.source.as_ref().is_some_and(|source| source.kind != "memo");
    let quote = has_quote.then(|| {
        let quote = SharedString::from(format!("“{}”", short(&from.quote)));
        div().text_caption(&style).text_color(c.text).line_clamp(3).child(quote)
    });
    let go = from.source.as_ref().and_then(|source| source::way(source, cx));
    let memo = from.source.as_ref().filter(|source| source.kind == "memo").map(|source| source.id);
    let leads = go.is_some() || memo.is_some();
    let page = page.clone();
    div()
        .id(("origin", at))
        .flex()
        .items_start()
        .gap(px(12.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(9.))
        .child(icon.size(px(17.)).flex_none().mt(px(2.)).text_color(c.text_secondary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_body(&style).truncate().child(first))
                .child(div().text_caption(&style).child(second))
                .children(quote),
        )
        .when(leads, |this| {
            let open = move |window: &mut Window, cx: &mut App| {
                close_dialog(window, cx);
                match (&go, memo) {
                    (Some(go), _) => go(window, cx),
                    (None, Some(memo)) => page.update(cx, |_, cx| cx.emit(Leads::Memory(of, memo))),
                    (None, None) => {}
                }
            };
            this.cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(move |_, window, cx| open(window, cx))
                .child(Icon::ChevronRight.size(px(13.)).flex_none().mt(px(4.)).text_color(c.text_tertiary))
        })
        .into_any_element()
}
