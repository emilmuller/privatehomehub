//! What needs somebody, in as few words as there is room for, and whether they should hear of it now.

use hub_protocol::{ai::Notification, notices::Weight};
use hub_words::shortened;
use hub_written::in_words;
use jiff::Timestamp;
use uuid::Uuid;

/// The first sentence of a text that has more to say than there is room for. One alone is no text any more, and has no
/// full stop.
pub fn in_short(text: &str) -> &str {
    /// What fits on one line, beside a button.
    const FITS: usize = 38;
    /// Shorter than this it is an abbreviation, or says too little.
    const LEAST: usize = 12;
    let mut ends = text.match_indices(". ").map(|(at, _)| at).filter(|at| *at >= LEAST);
    match ends.next() {
        Some(_) if text.chars().count() <= FITS => text,
        Some(end) => &text[..end],
        None => text.strip_suffix('.').unwrap_or(text),
    }
}

/// How a message begins without its formatting, for three lines.
pub fn beginning(text: &str) -> String {
    shortened(&in_words(text), 88)
}

/// Whether somebody should hear of it at this hour, wherever they are. At night only danger wakes them, and the rest is
/// still there in the morning.
pub fn is_worth_a_sound(weight: Weight, hour: i8) -> bool {
    match weight {
        Weight::Danger => true,
        Weight::Urgent => (7..22).contains(&hour),
        Weight::Matters | Weight::Note => false,
    }
}

/// What came while nothing on this device listened. `known` is what it has heard of since the app started, and
/// everything until `old` was there before.
pub fn missed(known: &[Notification], all: &[Notification], old: Timestamp) -> Vec<Uuid> {
    let is_known = |id: Uuid| known.iter().any(|known| known.id == id);
    let missed = all.iter().filter(|news| !news.read && news.created_at > old && !is_known(news.id));
    missed.map(|news| news.id).collect()
}

pub fn newest(all: &[Notification]) -> Timestamp {
    all.iter().map(|news| news.created_at).max().unwrap_or(Timestamp::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_becomes_its_first_sentence() {
        assert_eq!(in_short("Until 20:00."), "Until 20:00");
        assert_eq!(in_short("Sunday at 15:00. Rose asks you."), "Sunday at 15:00. Rose asks you.");
        assert_eq!(in_short("Sunday at 15:00. Rose asks if you are coming."), "Sunday at 15:00");
        let long = "10 GB of 271 GB left. When it's full, nothing new can be saved. Delete what you don't need.";
        assert_eq!(in_short(long), "10 GB of 271 GB left");
        let long = "Dr. Holm has time on Monday, on Tuesday and on Friday. Which of these days is best for all of you?";
        assert_eq!(in_short(long), "Dr. Holm has time on Monday, on Tuesday and on Friday");
    }

    #[test]
    fn only_danger_wakes_anybody() {
        let all = [Weight::Note, Weight::Matters, Weight::Urgent, Weight::Danger];
        assert_eq!(all.map(|weight| is_worth_a_sound(weight, 12)), [false, false, true, true]);
        assert_eq!(all.map(|weight| is_worth_a_sound(weight, 23)), [false, false, false, true]);
    }

    fn news(id: u128, at: i64, read: bool) -> Notification {
        Notification {
            id: Uuid::from_u128(id),
            title: "I need an answer from you".into(),
            text: "Which day suits you?".into(),
            urgent: true,
            conversation: None,
            repeats: true,
            about: None,
            created_at: Timestamp::from_second(at).unwrap(),
            read,
        }
    }

    #[test]
    fn what_came_while_the_computer_was_off_is_told_once() {
        let all = [news(4, 40, false), news(3, 30, true), news(2, 20, false), news(1, 10, false)];
        let missed = |known: &[Notification], old| missed(known, &all, Timestamp::from_second(old).unwrap());
        assert_eq!(missed(&[], 10), [4, 2].map(Uuid::from_u128), "whatever they have read somewhere else is no news");
        assert_eq!(missed(&all[..1], 10), [Uuid::from_u128(2)], "it was heard after something older had been missed");
        assert!(missed(&[], newest(&all).as_second()).is_empty(), "they have just signed in, or were told already");
    }
}
