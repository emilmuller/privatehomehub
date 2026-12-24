//! The screens for talking to the hub's AI.
//!
//! - [`talk`] turns what the hub sends into what people see. It draws nothing, so it can be tested without a window.
//! - `transcript` draws one topic, `timeline` puts all of them into one chat, and `composer` is where people write.
//! - `page` is that chat with everything around it, and `topics` what stands beside it.
//! - `jobs` is what the AI does by itself, `news` what it says without being asked, and `mind` what it knows and may do.
//! - `glance` is what Home says about it.
//! - `workshop` is where it makes things together with people, and `background` the commands that go on meanwhile.
//! - `hands` is how the AI works in folders on this computer, `changes` shows what it did there, and `terminal` the
//!   commands.
//! - `setup` is where the owner chooses the models of the home, and who steps in when one does not answer.
//! - [`bubble`] and [`days`] are what all chats look like, also those between people.

mod background;
pub mod bubble;
mod changes;
mod code;
mod composer;
pub mod days;
mod exactly;
mod glance;
mod hands;
mod ideas;
mod jobs;
mod json;
mod mind;
mod model;
pub mod motion;
mod naming;
mod news;
pub mod offers;
mod page;
mod preview;
mod setup;
pub mod talk;
mod terminal;
mod timeline;
mod topics;
mod transcript;
mod workshop;

use std::rc::Rc;

use gpui_kit::App;
use hub_app::{Section, go_to_and};
use hub_ui::Icon;

pub use glance::AtHand;
pub use hub_elements_ui::{look, written};
pub use mind::MIND;
pub use model::ModelInUse;
pub use naming::Naming;
pub use page::{Assistant, Back, ComeForward};
pub use setup::{MODELS, SEARCH};
pub use transcript::{InChat, Moved, Shape, Transcript};

/// One of the chats in Messages, so it has no window of its own. Only its topics can have one.
pub const ASSISTANT: Section =
    Section::new("assistant", "Assistant", Icon::Sparkle, |window, cx| Assistant::of(window, cx).into())
        .within("messages", |window, cx| Assistant::of(window, cx).update(cx, Assistant::show_all))
        .starts(|cx| {
            hands::start(cx);
            // It hears of news for as long as somebody is signed in, whatever windows are open.
            Assistant::listening(cx);
        })
        .things(page::thing)
        .opens(|thing, _| {
            let topic = thing.is("conversations", "conversation")?;
            Some(Rc::new(move |_, cx| {
                if let Some(topic) = page::thing(&topic.to_string(), cx) {
                    hub_app::show(topic, cx);
                }
            }))
        })
        .finds(topics::find_everywhere);

/// Where people make things with the AI, in folders on their computers.
pub const WORKSHOP: Section =
    Section::new("workshop", "Workshop", Icon::Named("tools"), |window, cx| workshop::Workshop::of(window, cx).into())
        .size(1240., 820.);

/// Asks the AI from anywhere in the app, and shows the answer.
pub fn ask(words: String, cx: &mut App) {
    go_to_and(
        ASSISTANT.id,
        move |window, cx| Assistant::of(window, cx).update(cx, |assistant, cx| assistant.ask(words, cx)),
        cx,
    );
}
