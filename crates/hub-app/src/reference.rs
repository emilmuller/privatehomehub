//! Opens anything in the hub of which only the name is known that the search and the wiki give it.

use std::rc::Rc;

use gpui_kit::{App, Global, Window};
use hub_client::protocol::{Audience, notices::Thing, search::Found};
use hub_ui::Icon;
use jiff::Timestamp;
use uuid::Uuid;

use crate::words::capital;

/// Something in the hub, whichever part of it keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The part of the hub that keeps it, such as `files`. Together with the id it says which thing it is.
    pub source: String,
    pub id: Uuid,
    /// What it is, such as `event`.
    pub kind: String,
    /// The part of it that is meant, such as a message in a conversation.
    pub part: Option<Uuid>,
    pub at: Option<Timestamp>,
    pub audience: Audience,
}

/// Opens it, from the window that is in front.
pub type Go = Rc<dyn Fn(&mut Window, &mut App)>;

/// Asks the sections which of them can open it. The app knows all sections and sets this.
pub struct Ways(pub fn(&Reference, &App) -> Option<Go>);

impl Global for Ways {}

/// Opens what a notice, a task or a page of the assistant is about. The app knows all sections and sets this.
pub struct Opens {
    /// Next to where somebody clicked if it is small.
    pub here: fn(&Thing, &mut Window, &mut App),
    pub from_afar: fn(&Thing, &mut App),
}

impl Global for Opens {}

/// Shows it in the part of the app that it belongs to, next to where somebody clicked if it is small.
pub fn open_thing(thing: &Thing, window: &mut Window, cx: &mut App) {
    if let Some(open) = cx.try_global::<Opens>().map(|opens| opens.here) {
        open(thing, window, cx);
    }
}

/// The same for whoever is in no window, such as somebody who clicks a notification.
pub fn open_thing_from_afar(thing: &Thing, cx: &mut App) {
    if let Some(open) = cx.try_global::<Opens>().map(|opens| opens.from_afar) {
        open(thing, cx);
    }
}

impl Reference {
    /// Its id, if it is of this kind.
    pub fn is(&self, source: &str, kind: &str) -> Option<Uuid> {
        (self.source == source && self.kind == kind).then_some(self.id)
    }

    /// `None` for what has no place of its own in the app.
    pub fn way(&self, cx: &App) -> Option<Go> {
        (cx.try_global::<Ways>()?.0)(self, cx)
    }

    pub fn icon(&self) -> Icon {
        icon_of_kind(&self.kind)
    }
}

impl From<&Found> for Reference {
    fn from(found: &Found) -> Self {
        Self {
            source: found.source.clone(),
            id: found.id,
            kind: found.kind.clone(),
            part: found.part_id,
            at: found.at,
            audience: found.audience,
        }
    }
}

/// What it is, for a label. The assistant gives its tables names such as `school_trips`.
pub fn kind_in_words(kind: &str) -> String {
    match kind {
        "mail" => "Email".into(),
        "memo" => "Memory".into(),
        "wiki" => "Wiki page".into(),
        "to_dos" => "To-do".into(),
        kind => capital(&kind.replace('_', " ")),
    }
}

/// What it is in, such as a calendar or a list. A row also says which table it is from, and that is its kind already.
pub fn places_in_words<'a>(kind: &str, within: &'a str) -> impl Iterator<Item = &'a str> {
    let kind = kind.replace('_', " ");
    within.split(", ").filter(move |one| !one.is_empty() && !one.eq_ignore_ascii_case(&kind))
}

/// What stands for this kind of thing everywhere in the app.
pub fn icon_of_kind(kind: &str) -> Icon {
    match kind {
        "event" => Icon::Calendar,
        "calendar" => Icon::Calendar,
        "person" => Icon::Person,
        "photo" | "picture" => Icon::Photos,
        "video" => Icon::Video,
        "album" => Icon::Album,
        "folder" => Icon::Folder,
        "file" => Icon::File,
        "mail" => Icon::Named("mail"),
        "paper" => Icon::Named("mail-open"),
        "post" => Icon::Named("posts"),
        "note" => Icon::Named("pin"),
        "message" | "chat" => Icon::Comment,
        "conversation" => Icon::Assistant,
        "scheduled_task" => Icon::Clock,
        "wiki" => Icon::Book,
        "memo" => Icon::Notes,
        "web" => Icon::Globe,
        "hand" => Icon::Edit,
        "shared" => Icon::Named("share"),
        "skill" => Icon::Idea,
        "place" => Icon::Place,
        "to_dos" => Icon::Named("chores"),
        // The AI may have made a table for it, and its icon may be called like that.
        kind => Icon::named(kind).unwrap_or(Icon::Table),
    }
}
