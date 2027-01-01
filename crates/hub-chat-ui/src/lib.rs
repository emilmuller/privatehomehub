//! The screens for talking to the hub's AI.
//!
//! - `hub_views::conversation` turns what the hub sends into what people see, and `signs` has the icons and pictures for it.
//! - `assistant` is everything the app knows about the chats and projects, for all windows that show something of them.
//! - `transcript` draws one chat, `timeline` puts the days and what was said without being asked into it, and `composer` is
//!   where people write.
//! - `page` is what a window shows: a chat, the page of a project (`project`, with `details` beside it), or the one where
//!   something new begins (`start`). `list` stands beside it.
//! - `jobs` is the page of the scheduled tasks. [`tasks`] are the tasks themselves, which also stand in other sections.
//!   [`handling`] is what the AI does by itself when something comes in there. [`levels`] is how much it does by itself
//!   anywhere, and `autonomy` the page where people see all of that together. What it suggests is a notice like all
//!   others, and what it did is in the activity. `news` is what it says without being asked, and `mind` what it knows
//!   and may do.
//! - `acts` is all that a step did on the way to its result, `exactly` what went in and came out, and `how` what an answer
//!   as a whole took.
//! - `helpers` is who works on something together, beside a chat or as a page of its own, with the chats of the helpers.
//!   `crew` is what the hub says about them, and `lanes` the line of time that shows it.
//! - `watch` is the assistant's browser on the hub while it is used.
//! - `glance` is what Home says about it, and `page/panel.rs` is the small window that opens over whatever
//!   somebody does.
//! - `saved` is what it saved in the hub for an answer, and who can see that.
//! - `folder` is the work in a folder, and `background` the commands that go on meanwhile. `changes` shows what is different
//!   there afterwards, and `terminal` the commands.
//! - `hands` is how everything here asks for something on this computer or on another one that the person has.
//!   `this_computer` is how the AI works on this one, with the page that it makes there beside the chat. `workplace` knows what is in such a folder, `browse` picks one, and `computers` is where people add
//!   and remove their computers.
//! - `setup` is where the owner chooses the models of the home, and who steps in when one does not answer.
//! - [`bubble`] and [`days`] are what all chats look like, also those between people.

mod access;
mod acts;
mod assistant;
mod attached;
mod autonomy;
mod background;
mod browse;
pub mod bubble;
mod changes;
mod code;
mod composer;
mod computers;
mod crew;
pub mod days;
mod deleting;
mod details;
mod exactly;
mod folder;
mod glance;
pub mod handling;
mod hands;
mod helpers;
mod how;
mod jobs;
mod json;
mod lanes;
pub mod levels;
mod list;
mod mention;
mod mind;
mod model;
pub mod model_input;
pub mod motion;
mod naming;
mod news;
mod own_hands;
mod page;
mod places;
mod plan;
mod planned;
mod project;
mod saved;
mod setup;
mod signs;
mod start;
mod take_over;
pub mod tasks;
mod terminal;
#[cfg_attr(target_family = "wasm", path = "this_computer_in_browser.rs")]
mod this_computer;
mod timeline;
mod transcript;
mod uses;
mod watch;
mod websites;
mod who_sees;
mod workplace;

use std::{path::PathBuf, rc::Rc};

use gpui_kit::{AnyView, App, Window};
use hub_app::{Create, Section, Seen, Taker, kept, offer_standing, sections_within};
use hub_ui::Icon;

pub use assistant::Assistant;
pub use computers::COMPUTERS;
pub use glance::AtHand;
pub use hub_elements_ui::{links, look, written};
pub use list::{NAME as LIST, WIDTH as LIST_WIDTH};
pub use mind::MIND;
pub use model::where_it_goes;
pub use naming::Naming;
pub use page::{AtField, PANEL, PANEL_RADIUS, Page, at_field, begin, panel, show, when_at_field};
pub use setup::MODELS;
pub use signs::mood;
pub use transcript::{InChat, Moved, Shape, Transcript};
pub use websites::Websites;

/// Chats with the assistant, and the projects they belong to.
pub const ASSISTANT: Section =
    Section::new("assistant", "Assistant", Icon::Assistant, |window, cx| Page::of(window, cx).into())
        .seen(Seen::Each)
        .about("Ask questions and get things done")
        .also("ai, chatgpt, claude, gemini, copilot, chatbot, help, jarvis, hjelp")
        .size(1240., 820.)
        .comes_back()
        .creates(
            Create::of("New chat", |window, cx| {
                Page::of(window, cx).update(cx, |page, cx| {
                    page.start(None, cx);
                    page.write(window, cx);
                });
            })
            .also("ask a question, ask the ai"),
        )
        .also_creates(&[Create::of("New project", |window, cx| {
            Page::of(window, cx).update(cx, |page, cx| page.new_project(window, cx));
        })])
        .starts(|cx| {
            hands::start(cx);
            // It hears of news for as long as somebody is signed in, whatever windows are open.
            Assistant::listening(cx);
            offer_standing(tasks::STANDING, cx);
        })
        .things(page::thing)
        .takes(|_, _| vec![Taker::new(ASSISTANT.icon, "Assistant", "In a new chat", ask_about)])
        .opens(|thing, cx| {
            if let Some(project) = thing.is("home", "project") {
                return Some(Rc::new(move |_, cx| begin(Some(project), cx)));
            }
            if let Some(task) = thing.is("tasks", "scheduled_task") {
                return Some(Rc::new(move |_, cx| {
                    page::in_the_window(move |page, _, cx| page.show_task(task, cx), cx)
                }));
            }
            let (chat, entry) = (thing.is("conversations", "conversation")?, thing.part);
            // Somebody else's, or it was deleted.
            if kept::<Assistant>(cx).is_some_and(|assistant| !assistant.read(cx).has(chat)) {
                return None;
            }
            Some(Rc::new(move |_, cx| list::open(chat, entry, cx)))
        });

/// Begins a chat about files of this computer, from anywhere in the app. Whoever asks writes the question.
pub fn ask_about(files: Vec<PathBuf>, cx: &mut App) {
    page::in_the_window(move |page, window, cx| page.ask_about(&files, window, cx), cx);
}

/// Asks the AI from anywhere in the app, and shows the answer.
pub fn ask(words: String, cx: &mut App) {
    page::in_the_window(move |page, window, cx| page.ask(words, None, window, cx), cx);
}

/// Code in the colors of its language, only to read and to copy.
pub fn code(text: &str, language: &str, id: &'static str, cx: &App) -> gpui_kit::AnyElement {
    let code =
        hub_views::conversation::code::Code { text: text.into(), language: Some(language.into()), first_line: 1 };
    code::draw(&code, id, cx)
}

/// Opens a new chat with the beginning of what somebody wants to say, such as “Change the automation “Lights”: ”.
pub fn write_about(words: String, cx: &mut App) {
    page::in_the_window(move |page, window, cx| page.write_about(&words, window, cx), cx);
}

/// Shows the page of a section that is [within](Section::within) the one of the assistant, in the window that has that.
pub fn show_part(section: &'static str, page: impl Into<AnyView>, window: &mut Window, cx: &mut App) {
    if let Some(section) = sections_within(ASSISTANT.id, cx).into_iter().find(|part| part.id == section) {
        Page::of(window, cx).update(cx, |this, cx| this.show_part(section, page.into(), cx));
    }
}

/// The same for words that the AI wrote itself, on something that somebody pressed.
pub fn press(hub_elements_ui::Pressed { words, on }: hub_elements_ui::Pressed, cx: &mut App) {
    page::in_the_window(move |page, window, cx| page.ask(words, Some(on), window, cx), cx);
}
