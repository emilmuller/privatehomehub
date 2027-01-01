//! The wiki: what the family and each person know, on pages whose every line says where it is known from. And what the
//! assistant goes by, which is on such pages too.
//!
//! [`page`] has the list of all pages, and beside it one of these: the [`overview`], the [`memories`], a page to read
//! ([`whole`]), a page to write ([`editor`]), or the [`tables`] of the databases. [`guide`] shows the [`instructions`] and
//! the [`skills`] in the window of the assistant. What several audiences have written about
//! the same is one page here, and [`reading`] is one of its parts. [`pages`] knows all of them. `hub_views::wiki` says what
//! belongs together, makes something to draw of the lines of a page and changes them, [`source`] opens what they are known
//! from, and [`sign`] is the picture that a table is known by. What can be done with a page is in [`deeds`], and [`pictures`] puts them into its text.

mod deeds;
mod editor;
mod guide;
mod instructions;
mod live;
mod memories;
mod overview;
mod page;
mod pages;
mod pictures;
mod reading;
mod sign;
mod skills;
mod source;
mod tables;
mod whole;

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};
use hub_app::{Create, Go, Part, Reference, Section, Seen, Thing, go_to_and, kept, show};
use hub_chat_ui::{ASSISTANT, show_part};
use hub_client::protocol::Audience;
use hub_ui::Icon;
use uuid::Uuid;

use guide::{Guide, Told};
use page::{Here, WikiPages};
use pages::Pages;
use reading::Leads;

pub const WIKI: Section = Section::new("wiki", "Wiki", Icon::Book, |window, cx| WikiPages::of(window, cx).into())
    .seen(Seen::Each)
    .about("Facts about your family and home")
    .also("knowledge, notes, how things work at home, recipes, manuals, oppskrifter")
    .size(SIZE.0, SIZE.1)
    .parts(&[
        Part::of("Memories", Icon::Notes)
            .also("what does it know about me, what the assistant remembers, forget something, delete memory, husker")
            .entered(enter_memories),
        Part::of("Tables", Icon::Table).entered(enter_tables),
    ])
    .starts(|cx| drop(Pages::all(cx)))
    .things(|key, _| Some(thing_at(Here::from_key(key)?, "Wiki".into())))
    .opens(opens)
    .creates(
        Create::of("New page", |window, cx| {
            WikiPages::of(window, cx).update(cx, |page, cx| page.new_page(window, cx));
        })
        .also("write something down, save recipe, note to remember, ny side"),
    );

/// What people want the assistant to do, whatever it is about.
pub const INSTRUCTIONS: Section =
    Section::new(hub_app::INSTRUCTIONS, "Instructions", Icon::Named("checklist"), |window, cx| {
        Guide::all(Told::Instructions, window, cx).into()
    })
    .seen(Seen::Each)
    .unlisted()
    .about("What you want your assistant to do")
    .also(
        "tell the assistant how to answer, system prompt, custom instructions, rules for the assistant, claude.md, \
         agents.md, copilot instructions, instruksjoner",
    )
    .within(ASSISTANT.id, |window, cx| {
        let all = Guide::all(Told::Instructions, window, cx);
        show_part(hub_app::INSTRUCTIONS, all, window, cx);
    });

/// How the assistant does certain kinds of work.
pub const SKILLS: Section =
    Section::new(hub_app::SKILLS, "Skills", Icon::Idea, |window, cx| Guide::all(Told::Skill, window, cx).into())
        .seen(Seen::Each)
        .unlisted()
        .about("How your assistant does certain kinds of work")
        .also("teach the assistant something, skill.md, agent skills, claude skills, plugins, ferdigheter")
        .within(ASSISTANT.id, |window, cx| {
            let all = Guide::all(Told::Skill, window, cx);
            show_part(hub_app::SKILLS, all, window, cx);
        })
        .creates(Create::of("Add skill", hub_connectors_ui::add_skill).also("import skill, install skill, skill.md"))
        .also_creates(&[Create::of("New skill", |_, cx| guide::write_skill(cx))]);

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

/// Opens a page, from anywhere in the app: in the wiki, or with the assistant if it is one of its instructions or skills.
pub fn show_wiki_page(of: Audience, page: Uuid, cx: &mut App) {
    match told(of, page, cx) {
        Some(kind) => guide::show(kind, of, page, cx),
        None => show(thing_at(Here::Page(of, page), WIKI.name.into()), cx),
    }
}

/// What a page says to the assistant. Nothing if it is one of the wiki, or if nobody knows it yet.
fn told(of: Audience, page: Uuid, cx: &App) -> Option<Told> {
    kept::<Pages>(cx)?.read(cx).card(of, page).and_then(Told::of)
}

/// Does in the wiki what somebody asked for elsewhere.
fn follow(leads: Leads, cx: &mut App) {
    let go = move |window: &mut Window, cx: &mut App| {
        WikiPages::of(window, cx).update(cx, |page, cx| page.follow(&leads, window, cx));
    };
    go_to_and(WIKI.id, go, cx);
}

fn opens(reference: &Reference, cx: &App) -> Option<Go> {
    let of = reference.audience;
    let here = match reference.source.as_str() {
        "wiki" => {
            // What is private on a page is found apart from the rest, and says which page it is.
            let page = reference.part.unwrap_or(reference.id);
            // One that has just been added may not be among the others yet.
            let kind = match reference.kind.as_str() {
                "skill" => Some(Told::Skill),
                "instructions" => Some(Told::Instructions),
                _ => told(of, page, cx),
            };
            if let Some(kind) = kind {
                return Some(Rc::new(move |_, cx| guide::show(kind, of, page, cx)));
            }
            Here::Page(of, page)
        }
        "memos" => Here::Memories(Some((of, reference.id))),
        _ => return None,
    };
    let title: SharedString = "Wiki".into();
    Some(Rc::new(move |_, cx| show(thing_at(here.clone(), title.clone()), cx)))
}
