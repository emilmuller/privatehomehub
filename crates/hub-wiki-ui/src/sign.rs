//! What a page is known by at a glance: the face of whoever it is about, or else what fits its name, such as a boiler. Any
//! other page has a book.

use std::{cell::RefCell, collections::HashMap};

use gpui_kit::prelude::*;
use gpui_kit::{App, IntoElement, Pixels, Styled, div, size};
use hub_app::HomePeople;
use hub_client::protocol::wiki::WikiCard;
use hub_ui::{ActiveStyle, Avatar, Icon, Picture, Travels, fitting_icon, travels};
use uuid::Uuid;

#[derive(Clone)]
enum Sign {
    Face(Uuid, String),
    Emoji(String),
    Book,
}

impl Sign {
    fn of(card: &WikiCard, cx: &App) -> Self {
        if let Some(person) = HomePeople::called(&card.name, cx) {
            return Self::Face(person, HomePeople::name(person, cx).unwrap_or(&card.name).to_owned());
        }
        thread_local! {
            /// Going through all emoji takes a moment, and a list asks again whenever it's drawn.
            static KNOWN: RefCell<HashMap<(String, String), Option<String>>> = RefCell::default();
        }
        let known = KNOWN.with_borrow_mut(|known| {
            let guess = || {
                let people: Vec<&str> = HomePeople::all(cx).iter().map(|person| person.name.as_str()).collect();
                // The name of a teacher says nothing, but what the page is about does.
                fitting_icon(&card.name, &people, None).or_else(|| fitting_icon(&card.about, &people, None))
            };
            known.entry((card.name.clone(), card.about.clone())).or_insert_with(guess).clone()
        });
        known.map_or(Self::Book, Self::Emoji)
    }

    fn draw(self, size: Pixels, cx: &App) -> impl IntoElement + use<> {
        let sign = div().flex_none().size(size).flex().items_center().justify_center();
        match self {
            Self::Face(person, name) => sign.child(Avatar::new(name).of(person).size(size)),
            Self::Emoji(emoji) => sign.child(Picture::new(&emoji).size(size)),
            // Its lines go up to its edges, which those of the others don't.
            Self::Book => sign.child(Icon::Book.size(size * 0.9).text_color(cx.style().colors.accent_text)),
        }
    }
}

/// For a list that stays where it is when the page opens.
pub fn sign(card: &WikiCard, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    Sign::of(card, cx).draw(size, cx)
}

/// For a card, and for the top of the page that it opens.
pub fn sign_that_travels(card: &WikiCard, long: Pixels, cx: &App) -> Travels {
    let sign = Sign::of(card, cx);
    travels(card.id, size(long, long), move |size, _, cx| sign.draw(size.width, cx))
}
