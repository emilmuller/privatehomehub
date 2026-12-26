//! When a note is removed from the wall: how somebody chooses that, and how it is said.

use gpui_kit::{Anchor, App, Window};
use hub_app::moments;
use hub_client::protocol::{Note, NoteEnd, NoteStays};
use hub_ui::{Button, Icon, Menu, Picked};
use hub_views::moments::to_be_removed;
use jiff::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    /// The assistant reads it from the words.
    Automatically,
    At(Timestamp),
    /// Until somebody removes it.
    Never,
}

impl Ends {
    pub fn of(stays: NoteStays, has_assistant: bool) -> Self {
        match stays {
            NoteStays::Automatically if has_assistant => Self::Automatically,
            NoteStays::Automatically | NoteStays::UntilRemoved => Self::Never,
            NoteStays::Until(until) => Self::At(until),
        }
    }

    pub fn of_note(note: &Note) -> Self {
        match (note.chosen_by, note.until) {
            (NoteEnd::Person, Some(until)) => Self::At(until),
            (NoteEnd::Person, None) => Self::Never,
            (NoteEnd::Assistant | NoteEnd::Undecided, _) => Self::Automatically,
        }
    }

    /// On the button that opens the menu.
    pub fn in_words(self) -> String {
        match self {
            Self::Automatically => "Remove automatically".into(),
            Self::At(until) => format!("Remove {}", moments::until(until)),
            Self::Never => "Keep until removed".into(),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Automatically => Icon::Assistant,
            Self::At(_) => Icon::Clock,
            Self::Never => Icon::Named("pin"),
        }
    }
}

/// Lets somebody choose. `then` hears what they chose.
pub fn menu(
    button: Button,
    ends: Ends,
    has_assistant: bool,
    then: impl Fn(NoteStays, &mut Window, &mut App) + Clone + 'static,
) -> Menu {
    let now = moments::now();
    let ahead = to_be_removed(now);
    let automatically = has_assistant.then(|| {
        let automatically = Picked::from("Automatically").icon(Icon::Assistant).chosen(ends == Ends::Automatically);
        automatically.note("The assistant chooses a time from the text")
    });
    let first = usize::from(has_assistant);
    let never = Picked::from("When someone removes it").icon(Icon::Named("pin")).chosen(ends == Ends::Never);
    let mut options: Vec<Picked> = automatically.into_iter().chain([never]).collect();
    options[0] = options[0].clone().heading("Remove this note");
    options.extend(moments::options("At a certain time", &ahead, now));
    hub_ui::menu("ends", button, Anchor::TopRight, options, move |index, window, cx| {
        if index < first {
            return then(NoteStays::Automatically, window, cx);
        }
        if index == first {
            return then(NoteStays::UntilRemoved, window, cx);
        }
        let then = then.clone();
        let at = move |at, window: &mut Window, cx: &mut App| then(NoteStays::Until(at), window, cx);
        moments::picked(&ahead, index - first - 1, "Remove note", "Done", at, window, cx);
    })
}
