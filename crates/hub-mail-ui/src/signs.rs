//! How the parts of mail look: the icons of places, and colors for what presses.

use gpui_kit::Hsla;
use hub_client::protocol::mail::Place;
use hub_ui::{Colors, Icon};
use hub_views::mail::{Filter, Urgency};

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

pub fn color_of(urgency: Urgency, colors: &Colors) -> Hsla {
    match urgency {
        Urgency::Late => colors.critical,
        Urgency::Soon => colors.waiting_text,
        Urgency::Later => colors.text_secondary,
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
