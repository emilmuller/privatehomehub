//! How the parts of mail look: the icons of places and filters, and an address in a list of a few.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, SharedString, div, px};
use hub_client::protocol::mail::Place;
use hub_ui::{ActiveStyle, Button, Icon, StyledText};
use hub_views::mail::Filter;

pub fn icon_of(place: Place) -> Icon {
    match place {
        Place::Inbox(_) => crate::INBOX,
        Place::ToAnswer => Icon::Reply,
        Place::ToDo => Icon::Check,
        Place::Flagged => Icon::Named("flag-it"),
        Place::Snoozed => Icon::Clock,
        Place::Awaiting => Icon::Bell,
        Place::Label(_) => Icon::Named("tag"),
        Place::Sent => Icon::Send,
        Place::Archive => Icon::Archive,
        Place::Spam => Icon::Named("not-allowed"),
        Place::Trash => Icon::Delete,
        Place::Folder(_) => Icon::Folder,
        Place::Everywhere => Icon::Search,
    }
}

pub fn icon_of_filter(filter: Filter) -> Icon {
    match filter {
        Filter::Unread => crate::ENVELOPE,
        Filter::Flagged => Icon::Named("flag-it"),
        Filter::Files => Icon::Attach,
        Filter::Week | Filter::Month | Filter::Year | Filter::Older => Icon::Calendar,
    }
}

/// Somebody in a list of a few, with the button that takes them out of it.
pub fn one_of_a_few(who: impl Into<SharedString>, take: Button, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(10.))
        .pr(px(3.))
        .rounded_full()
        .bg(c.control)
        .text_caption(&style)
        .text_color(c.text)
        .child(who.into())
        .child(take.small())
}
