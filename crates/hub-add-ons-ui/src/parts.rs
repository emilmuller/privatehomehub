//! What an add-on is and can access, for whoever decides about sending it or adding it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, SharedString, div, px};
use hub_client::protocol::add_ons::{Area, Contents, Need};
use hub_ui::{DetailRows, Details, Icon, Notice, Style, StyledText, Tone};

/// A part of a dialog under a quiet name.
pub fn part(title: &'static str, content: impl IntoElement, style: &Style) -> AnyElement {
    let title = div().text_caption(style).text_color(style.colors.text_secondary).child(title);
    div().flex().flex_col().gap(px(6.)).child(title).child(content).into_any_element()
}

pub fn line(icon: Icon, words: impl Into<SharedString>, style: &Style) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(icon.size(px(16.)).flex_none().text_color(style.colors.text_secondary))
        .child(div().flex_1().min_w_0().text_body(style).child(words.into()))
        .into_any_element()
}

fn icon_of(area: Area) -> Icon {
    match area {
        Area::People => Icon::People,
        Area::Birthdays => Icon::Cake,
        Area::Calendar => Icon::Calendar,
        Area::ToDos => Icon::Check,
        Area::Unknown => Icon::Info,
    }
}

/// What it can access, and that there is nothing else.
pub fn permissions(needs: &[Need], style: &Style) -> AnyElement {
    let lines = needs.iter().map(|need| line(icon_of(need.area), need.to_string(), style));
    let rest = match needs.is_empty() {
        true => "Only what is saved on the page itself. No access to other data, devices or the internet",
        false => "No access to other data, devices or the internet",
    };
    let rest = line(Icon::Lock, rest, style);
    part("Permissions", div().flex().flex_col().gap(px(6.)).children(lines).child(rest), style)
}

/// What it keeps, in the words of its tables.
pub fn saves(contents: &Contents, style: &Style) -> Option<AnyElement> {
    let tables = contents.tables.iter().map(|table| {
        // What only the database needs says nothing to anybody.
        let is_plain = |column: &&String| *column != "id" && !column.ends_with(" id");
        let columns: Vec<&str> = table.columns.iter().filter(is_plain).map(String::as_str).collect();
        match columns.is_empty() {
            true => hub_app::words::capital(&table.name),
            false => format!("{}: {}", hub_app::words::capital(&table.name), columns.join(", ")),
        }
    });
    let lines: Vec<_> = tables.map(|words| line(Icon::Named("database"), words, style)).collect();
    (!lines.is_empty()).then(|| part("Data it saves", div().flex().flex_col().gap(px(6.)).children(lines), style))
}

/// What the hub downloads for it.
pub fn libraries(contents: &Contents, style: &Style) -> Option<AnyElement> {
    let words = format!("{}, downloaded from npm", contents.libraries.join(", "));
    (!contents.libraries.is_empty()).then(|| part("Libraries", line(Icon::Download, words, style), style))
}

/// The program, for those who want to read it.
pub fn code(contents: &Contents, style: &Style) -> AnyElement {
    let code = div()
        .id("program")
        .max_h(px(320.))
        .p(px(12.))
        .rounded(style.metrics.control_radius)
        .bg(style.colors.subtle_hover)
        .overflow_y_scroll()
        .text_code(style)
        .child(contents.program.clone());
    let details = Details::new("code", DetailRows::new().whole(code)).alone("Code");
    div().mx(px(-20.)).child(details).into_any_element()
}

pub fn trouble(words: Option<SharedString>) -> Option<Notice> {
    words.map(|words| Notice::new(Tone::Critical, words))
}
