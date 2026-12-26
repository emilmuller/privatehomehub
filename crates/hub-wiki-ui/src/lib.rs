//! The wiki: what the family and each person know, on pages whose every line says where it is known from.
//!
//! [`page`] has the list of all pages, and beside it one of these: the [`overview`], the [`memories`], the
//! [`instructions`], a page to read
//! ([`whole`]) or a page to write ([`editor`]). What several audiences have written about the same is one page here, and
//! [`reading`] is one of its parts. [`pages`] knows all of them. `hub_views::wiki` says what belongs together, makes
//! something to draw of the lines of a page and changes them, [`source`] opens what they are known from, and [`sign`] is the
//! picture that a page is known by. What can be done with a page is in [`deeds`].

mod deeds;
mod editor;
mod instructions;
mod live;
mod memories;
mod overview;
mod page;
mod pages;
mod reading;
mod sign;
mod source;
mod whole;

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};
use hub_app::{Go, Reference, Section, Thing, show};
use hub_client::protocol::Audience;
use hub_ui::Icon;

pub use instructions::Instructions;
use page::{Here, WikiPages};
use uuid::Uuid;

pub const WIKI: Section = Section::new("wiki", "Wiki", Icon::Book, |window, cx| WikiPages::of(window, cx).into())
    .about("Facts about your family and home")
    .size(SIZE.0, SIZE.1)
    .things(|key, _| Some(thing_at(Here::from_key(key)?, "Wiki".into())))
    .opens(opens)
    .creates("New page", |window, cx| {
        WikiPages::of(window, cx).update(cx, |page, cx| page.new_page(window, cx));
    });

const SIZE: (f32, f32) = (1180., 780.);

/// The list on the left, by name and how wide it is.
const LIST: (&str, f32) = ("wiki-list", 260.);

/// The wiki with this in front, for a window or a tab of its own.
fn thing_at(here: Here, title: SharedString) -> Thing {
    let make = move |window: &mut Window, cx: &mut App| WikiPages::at(here, window, cx);
    Thing::new(here.key(), title, WIKI.icon, SIZE, make)
}

/// Opens a page of the wiki, from anywhere in the app.
pub fn show_wiki_page(of: Audience, page: Uuid, cx: &mut App) {
    show(thing_at(Here::Page(of, page), WIKI.name.into()), cx);
}

fn opens(reference: &Reference, _: &App) -> Option<Go> {
    let of = reference.audience;
    let here = match reference.source.as_str() {
        // What is private on a page is found apart from the rest, and says which page it is.
        "wiki" => Here::Page(of, reference.part.unwrap_or(reference.id)),
        "memos" => Here::Memories(Some((of, reference.id))),
        _ => return None,
    };
    let title: SharedString = "Wiki".into();
    Some(Rc::new(move |_, cx| show(thing_at(here, title.clone()), cx)))
}
