//! What a table is known by at a glance: the icon that its things have everywhere else, or what fits its name.
//!
//! A page has none, and neither has its place in the list. Whoever wants a picture puts one in the text.

use std::{cell::RefCell, collections::HashMap};

use gpui_kit::prelude::*;
use gpui_kit::{App, IntoElement, Pixels, Styled, div};
use hub_app::{HomePeople, icon_of_kind};
use hub_client::protocol::tables::TableCard;
use hub_ui::{ActiveStyle, AppIcon, Icon, Picture, fitting_icon};

#[derive(Clone)]
enum Sign {
    Emoji(String),
    /// Where people know it from.
    App(Icon),
    Table,
}

impl Sign {
    fn that_fits(name: &str, about: &str, cx: &App) -> Self {
        thread_local! {
            /// Going through all emoji takes a moment, and a list asks again whenever it's drawn.
            static KNOWN: RefCell<HashMap<(String, String), Option<String>>> = RefCell::default();
        }
        let known = KNOWN.with_borrow_mut(|known| {
            let guess = || {
                let people: Vec<&str> = HomePeople::all(cx).iter().map(|person| person.name.as_str()).collect();
                fitting_icon(name, &people, None).or_else(|| fitting_icon(about, &people, None))
            };
            known.entry((name.to_owned(), about.to_owned())).or_insert_with(guess).clone()
        });
        known.map_or(Self::Table, Self::Emoji)
    }

    fn draw(self, size: Pixels, cx: &App) -> impl IntoElement + use<> {
        let sign = div().flex_none().size(size).flex().items_center().justify_center();
        match self {
            Self::Emoji(emoji) => sign.child(Picture::new(&emoji).size(size)),
            Self::App(icon) => sign.child(AppIcon::new(icon, size)),
            // Its lines go up to its edges, which those of the others don't.
            Self::Table => sign.child(Icon::Table.size(size * 0.9).text_color(cx.style().colors.accent_text)),
        }
    }
}

/// The sign of a table, for a list, for a card, and for the top of its page.
pub fn sign_of_table(card: &TableCard, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let sign = match &card.kind {
        Some(kind) => Sign::App(icon_of_kind(kind)),
        None if card.is_from_hub => Sign::Table,
        None => Sign::that_fits(&card.title, &card.about, cx),
    };
    sign.draw(size, cx)
}
