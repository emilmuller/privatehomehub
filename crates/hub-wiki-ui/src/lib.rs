//! The wiki: what the family and each person know, on pages whose every line says where it is known from.
//!
//! [`page`] has the list of all pages, and beside it one of these: the [`overview`], the [`memories`], a page to read
//! ([`reading`]) or a page to write ([`editor`]). [`blocks`] makes something to draw of the lines of a page, and
//! [`source`] opens what they are known from.

mod blocks;
mod change;
mod editor;
mod memories;
mod overview;
mod page;
mod reading;
mod source;
mod tree;
mod words;

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};
use hub_app::{Go, Reference, Section, Thing, show};
use hub_client::protocol::wiki::WikiOf;
use hub_ui::Icon;

use page::{Here, WikiPages};

pub const WIKI: Section = Section::new("wiki", "Wiki", Icon::Book, |window, cx| WikiPages::of(window, cx).into())
    .about("Facts about your family and home, with sources")
    .size(SIZE.0, SIZE.1)
    .tabbed()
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
    Thing::new(here.key(), title, WIKI.icon, SIZE, make).tabbed()
}

fn opens(reference: &Reference, _: &App) -> Option<Go> {
    let here = match reference.source.as_str() {
        // What is private on a page is found apart from the rest, and says which page it is.
        "wiki" => {
            let of = if reference.is_private { WikiOf::Mine } else { WikiOf::Home };
            Here::Page(of, reference.part.unwrap_or(reference.id))
        }
        "memos" => Here::Memories,
        _ => return None,
    };
    let title: SharedString = "Wiki".into();
    Some(Rc::new(move |_, cx| show(thing_at(here, title.clone()), cx)))
}
