//! When a note is removed from the wall: how somebody chooses that, and how it is said.

use gpui_kit::{Anchor, App, Window};
use hub_app::moments::{self, Moment};
use hub_client::protocol::{Note, NoteEnd, NoteStays};
use hub_ui::{Button, Icon, Menu, Picked};
use jiff::{Timestamp, ToSpan, civil::DateTime};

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
    pub fn in_words(self, now: DateTime) -> String {
        match self {
            Self::Automatically => "Remove automatically".into(),
            Self::At(until) => format!("Remove {}", moments::until_from(until, now)),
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

/// What people often mean. A day ends a minute before midnight, so that it says the right day.
fn ahead(now: DateTime) -> Vec<Moment> {
    let today = now.date();
    let in_hours = |hours: i64| {
        let at = now.saturating_add(hours.hours());
        // On the next five minutes, as people would say it.
        let odd = i64::from(at.minute() % 5);
        let at = at.date().at(at.hour(), at.minute(), 0, 0);
        if odd == 0 { at } else { at.saturating_add((5 - odd).minutes()) }
    };
    let end_of = |days: i64| today.saturating_add(days.days()).at(23, 59, 0, 0);
    let mut moments = vec![
        Moment { name: "In 1 hour", at: in_hours(1) },
        Moment { name: "In 3 hours", at: in_hours(3) },
        Moment { name: "Tonight", at: end_of(0) },
        Moment { name: "Tomorrow night", at: end_of(1) },
        Moment { name: "In a week", at: end_of(7) },
    ];
    // Late in the evening, tonight is sooner than the others.
    moments.retain(|moment| moment.name != "Tonight" || in_hours(3) < moment.at);
    moments
}

/// Lets somebody choose. `then` hears what they chose.
pub fn menu(
    button: Button,
    ends: Ends,
    has_assistant: bool,
    then: impl Fn(NoteStays, &mut Window, &mut App) + Clone + 'static,
) -> Menu {
    let now = moments::now();
    let ahead = ahead(now);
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

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn all_moments_are_ahead_and_in_order() {
        let day = date(2026, 12, 26);
        for hour in 0..24 {
            let now = day.at(hour, 58, 0, 0);
            let moments = ahead(now);
            assert!(moments[0].at > now && moments.is_sorted_by_key(|moment| moment.at), "{hour}");
        }
        assert_eq!(ahead(day.at(14, 21, 0, 0))[0].at, day.at(15, 25, 0, 0));
        assert!(ahead(day.at(22, 0, 0, 0)).iter().all(|moment| moment.name != "Tonight"));
    }
}
