//! The wiki: what the family and each person know, on pages whose every line says where it is known from.
//!
//! [`page`] has the list of all pages, and beside it one of these: the [`overview`], the [`memories`], the
//! [`instructions`], a page to read
//! ([`whole`]), a page to write ([`editor`]), or the [`tables`] of the databases. What several audiences have written about
//! the same is one page here, and [`reading`] is one of its parts. [`pages`] knows all of them. `hub_views::wiki` says what
//! belongs together, makes something to draw of the lines of a page and changes them, [`source`] opens what they are known
//! from, and [`sign`] is the picture that a page is known by. What can be done with a page is in [`deeds`].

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
mod tables;
mod whole;

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};
use hub_app::{Create, Go, Part, Reference, Section, Seen, Thing, show};
use hub_client::protocol::Audience;
use hub_ui::Icon;

use page::{Here, WikiPages};
use uuid::Uuid;

pub const WIKI: Section = Section::new("wiki", "Wiki", Icon::Book, |window, cx| WikiPages::of(window, cx).into())
    .seen(Seen::Each)
    .about("Facts about your family and home")
    .also("knowledge, notes, how things work at home, recipes, manuals, oppskrifter")
    .size(SIZE.0, SIZE.1)
    .parts(&[
        Part::of("Instructions", INSTRUCTIONS)
            .also("tell the assistant how to answer, system prompt, custom instructions, rules for the assistant")
            .entered(enter_instructions),
        Part::of("Skills", Icon::Idea).also("teach the assistant something").entered(enter_instructions),
        Part::of("Memories", Icon::Notes)
            .also("what does it know about me, what the assistant remembers, forget something, delete memory, husker")
            .entered(enter_memories),
        Part::of("Tables", Icon::Table).entered(enter_tables),
    ])
    .things(|key, _| Some(thing_at(Here::from_key(key)?, "Wiki".into())))
    .opens(opens)
    .creates(
        Create::of("New page", |window, cx| {
            WikiPages::of(window, cx).update(cx, |page, cx| page.new_page(window, cx));
        })
        .also("write something down, save recipe, wifi password, note to remember, ny side"),
    );

const INSTRUCTIONS: Icon = Icon::Named("checklist");

fn enter_instructions(window: &mut Window, cx: &mut App) {
    WikiPages::of(window, cx).update(cx, |page, cx| page.go(Here::Instructions, window, cx));
}

fn enter_memories(window: &mut Window, cx: &mut App) {
    WikiPages::of(window, cx).update(cx, |page, cx| page.go(Here::Memories(None), window, cx));
}

fn enter_tables(window: &mut Window, cx: &mut App) {
    WikiPages::of(window, cx).update(cx, |page, cx| page.go(Here::Tables, window, cx));
}

const SIZE: (f32, f32) = (1180., 780.);

/// The list on the left, by name and how wide it is.
const LIST: (&str, f32) = ("wiki-list", 260.);

/// The wiki with this in front, for a window or a tab of its own.
fn thing_at(here: Here, title: SharedString) -> Thing {
    let key = here.key();
    let make = move |window: &mut Window, cx: &mut App| WikiPages::at(here.clone(), window, cx);
    Thing::new(key, title, WIKI.icon, SIZE, make)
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
    Some(Rc::new(move |_, cx| show(thing_at(here.clone(), title.clone()), cx)))
}
