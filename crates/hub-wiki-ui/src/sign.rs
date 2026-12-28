//! What a page is known by at a glance: the face of whoever it is about, or an icon where there is no room for one, or else
//! what fits its name, such as a boiler. Any other page has a book.

use std::{cell::RefCell, collections::HashMap};

use gpui_kit::prelude::*;
use gpui_kit::{App, IntoElement, Pixels, Styled, div};
use hub_app::{HomePeople, icon_of_kind};
use hub_client::protocol::{tables::TableCard, wiki::WikiCard};
use hub_ui::{ActiveStyle, AppIcon, Avatar, Icon, LEAST_FACE, Picture, fitting_icon};
use uuid::Uuid;

use crate::guide::Told;

#[derive(Clone)]
enum Sign {
    Face(Uuid, String),
    Emoji(String),
    /// Where people know it from.
    App(Icon),
    Other(Icon),
}

impl Sign {
    fn of(name: &str, about: &str, other: Icon, cx: &App) -> Self {
        if let Some(person) = HomePeople::called(name, cx) {
            return Self::Face(person, HomePeople::name(person, cx).unwrap_or(name).to_owned());
        }
        thread_local! {
            /// Going through all emoji takes a moment, and a list asks again whenever it's drawn.
            static KNOWN: RefCell<HashMap<(String, String), Option<String>>> = RefCell::default();
        }
        let known = KNOWN.with_borrow_mut(|known| {
            let guess = || {
                let people: Vec<&str> = HomePeople::all(cx).iter().map(|person| person.name.as_str()).collect();
                // The name of a teacher says nothing, but what the page is about does.
                fitting_icon(name, &people, None).or_else(|| fitting_icon(about, &people, None))
            };
            known.entry((name.to_owned(), about.to_owned())).or_insert_with(guess).clone()
        });
        known.map_or(Self::Other(other), Self::Emoji)
    }

    fn draw(self, size: Pixels, cx: &App) -> impl IntoElement + use<> {
        let sign = div().flex_none().size(size).flex().items_center().justify_center();
        match self {
            Self::Face(person, name) if size >= LEAST_FACE => sign.child(Avatar::new(name).of(person).size(size)),
            Self::Face(..) => sign.child(Icon::Person.size(size * 0.9).text_color(cx.style().colors.accent_text)),
            Self::Emoji(emoji) => sign.child(Picture::new(&emoji).size(size)),
            Self::App(icon) => sign.child(AppIcon::new(icon, size)),
            // Its lines go up to its edges, which those of the others don't.
            Self::Other(icon) => sign.child(icon.size(size * 0.9).text_color(cx.style().colors.accent_text)),
        }
    }
}

/// The sign of a page, for a list, for a card, and for the top of the page itself.
pub fn sign(card: &WikiCard, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let (about, other) = match Told::of(card) {
        None => (card.about.as_str(), Icon::Book),
        // The description of a skill says when to use it, and that has all kinds of things in it.
        Some(told) => ("", told.icon()),
    };
    Sign::of(&card.name, about, other, cx).draw(size, cx)
}

/// The same for a table. What the hub brings has the icon that it has everywhere else.
pub fn sign_of_table(card: &TableCard, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let sign = match &card.kind {
        Some(kind) => Sign::App(icon_of_kind(kind)),
        None if card.is_from_hub => Sign::Other(Icon::Table),
        None => Sign::of(&card.title, &card.about, Icon::Table, cx),
    };
    sign.draw(size, cx)
}
