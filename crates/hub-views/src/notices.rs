//! What needs somebody, in as few words as there is room for, and whether they should hear of it now.

use hub_protocol::notices::Weight;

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

/// Whether somebody should hear of it at this hour, wherever they are. At night only danger wakes them, and the rest is
/// still there in the morning.
pub fn is_worth_a_sound(weight: Weight, hour: i8) -> bool {
    match weight {
        Weight::Danger => true,
        Weight::Urgent => (7..22).contains(&hour),
        Weight::Matters | Weight::Note => false,
    }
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
}
