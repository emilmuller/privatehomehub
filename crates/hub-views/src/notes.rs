//! Posts, and the notes on the wall at home: when a note goes, how much of the words is shown, and where notes hang.

use hub_protocol::{
    LONGEST_NOTE, Note, NoteEnd, NoteStays, Post,
    access::{AboutToShare, Instead, Reach},
};
use hub_words::Region;
use hub_written::in_words;
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Time};
use uuid::Uuid;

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
    pub fn in_words(self, now: &ZonedDateTime, region: &Region) -> String {
        match self {
            Self::Automatically => "Remove automatically".into(),
            Self::At(until) => format!("Remove {}", region.until(until, now)),
            Self::Never => "Keep until removed".into(),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Automatically => "assistant",
            Self::At(_) => "clock",
            Self::Never => "pin",
        }
    }
}

/// What somebody should know before others see their photos: how many of them, out of `all`, only they can see now.
pub fn about_private_photos(private: usize, all: usize, is_note: bool, is_for_home: bool) -> Option<String> {
    let whole = if is_for_home || is_note { "everyone at home" } else { "everyone who can see the post" };
    let does = if is_note { "Adding" } else { "Posting" };
    match private {
        0 => None,
        1 if all == 1 => Some(format!("This photo is private. {does} it shares it with {whole}.")),
        1 => Some(format!("One of these photos is private. {does} it shares it with {whole}.")),
        count => Some(format!("{count} of these photos are private. {does} them shares them with {whole}.")),
    }
}

/// What the assistant looks at before other homes see a post. `is_new` is one that can still become a note instead.
pub fn before_other_homes_see(text: &str, photos: Vec<Uuid>, reach: &Reach, is_new: bool) -> AboutToShare {
    let wall = Instead {
        id: "wall".into(),
        label: "Add to wall instead".into(),
        about:
            "as a short note that only the people at home see, such as where somebody is or what is missing, and that \
                is taken down once it is of no more use"
                .into(),
    };
    AboutToShare {
        kind: "post".into(),
        text: text.into(),
        files: photos,
        reach: reach.clone(),
        for_some: true,
        // Somebody writes a post for others.
        for_nobody: false,
        instead: Some(wall).filter(|_| is_new && text.chars().count() <= LONGEST_NOTE).into_iter().collect(),
    }
}

/// How wide a letter is compared to its size, a little more than most of them, because words don't fill their lines.
const LETTER: f32 = 0.56;

/// How many lines the words take in letters of this size, by a guess that is rather too high.
pub fn lines(words: &str, width: f32, size: f32) -> usize {
    let room = ((width / (size * LETTER)).floor() as usize).max(1);
    let lines = words.lines().map(|line| {
        let (mut count, mut used) = (1, 0);
        for word in line.split_whitespace().map(|word| word.chars().count()) {
            let with_gap = used + usize::from(used > 0) + word;
            if with_gap <= room {
                used = with_gap;
                continue;
            }
            // A word that is longer than a line goes on in the next one.
            count += usize::from(used > 0) + (word - 1) / room;
            used = (word - 1) % room + 1;
        }
        count
    });
    lines.sum()
}

/// Whether the words are few enough to be large where all of a note is shown. Not those with a link, because somebody
/// wants to click on it.
pub fn is_brief(text: &str) -> bool {
    text.chars().count() <= 140 && !text.contains("://") && !text.contains("www.")
}

/// The words without signs, line by line.
pub fn plain(text: &str) -> String {
    text.lines().map(in_words).collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// When it is over, or else when it came, in as few words as there is room for on a note.
pub fn when(post: &Post, now: &ZonedDateTime, region: &Region) -> String {
    match post.note.as_ref().and_then(|note| note.until) {
        Some(until) => {
            let until = until.to_zoned_datetime(now.time_zone().clone());
            format!("until {}", short(&until, now, region, true))
        }
        None => short(&post.at.to_zoned_datetime(now.time_zone().clone()), now, region, false),
    }
}

fn short(moment: &ZonedDateTime, now: &ZonedDateTime, region: &Region, is_ahead: bool) -> String {
    let (day, today) = (moment.date(), now.date());
    let next = if is_ahead { today.tomorrow() } else { today.yesterday() };
    let away = (day - today).get_days().abs();
    match () {
        () if day == today => region.time(moment.time()),
        () if next.as_ref().is_ok_and(|next| *next == day) => match is_ahead {
            // The end of today is the beginning of tomorrow.
            true if moment.time() == Time::midnight() => "midnight".into(),
            true if moment.time() < Time::constant(4, 0, 0, 0) => region.time(moment.time()),
            true => "tomorrow".into(),
            false => "yesterday".into(),
        },
        () if away < 7 => moment.strftime("%A").to_string(),
        () => moment.strftime("%-d %b").to_string(),
    }
}

/// When a note goes, for people who look at it closely. Nothing if it stays.
pub fn end_in_words(note: &Note, now: &ZonedDateTime, region: &Region) -> String {
    match (note.until, note.chosen_by) {
        (Some(until), _) => {
            let until = until.to_zoned_datetime(now.time_zone().clone());
            let time = region.time(until.time());
            let day = until.date();
            let end_of = until.time() == Time::midnight();
            let day = match () {
                () if end_of && day == now.date().saturating_add(1.day()) => {
                    return "Will be removed at midnight".into();
                }
                () if day == now.date() => "today".to_owned(),
                () if day == now.date().saturating_add(1.day()) => "tomorrow".to_owned(),
                () if (day - now.date()).get_days() < 7 => until.strftime("on %A").to_string(),
                () => until.strftime("on %-d %B").to_string(),
            };
            format!("Will be removed {day} at {time}")
        }
        (None, NoteEnd::Undecided) => "The assistant is choosing when to remove it".into(),
        (None, NoteEnd::Assistant | NoteEnd::Person) => "Stays until someone removes it".into(),
    }
}

/// What a screen reader says for it.
pub fn in_full(note: &Post, now: &ZonedDateTime, region: &Region) -> String {
    format!("{}: {}. {}", note.author.first_name(), in_words(&note.text), when(note, now, region))
}

/// What a post is about on one line, also if it is only photos.
pub fn in_short(post: &Post) -> String {
    let words = hub_written::in_short(&post.text);
    match post.photos.as_slice() {
        [one] if words.is_empty() => if one.video { "A video" } else { "A photo" }.into(),
        many if words.is_empty() => format!("{} photos", many.len()),
        _ => words,
    }
}

/// Words that are longer than this stand behind a click.
const LONG: usize = 900;

/// The first part of a long text, up to the end of a line or a word.
pub fn beginning(text: &str) -> Option<String> {
    // What is only a little longer may as well be there.
    if text.chars().count() <= LONG + LONG / 3 {
        return None;
    }
    let cut = text.char_indices().nth(LONG).map_or(text.len(), |(at, _)| at);
    let start = &text[..cut];
    let end = start.rfind('\n').filter(|end| *end > cut / 2).or_else(|| start.rfind(' ')).unwrap_or(cut);
    Some(format!("{}…", start[..end].trim_end()))
}

/// The column and the row of each, in the order in which they come. Each takes the first gap that it fits in, so the newest
/// ones are at the top and there are no holes between them.
pub fn pack(wide: impl IntoIterator<Item = bool>, columns: usize) -> Vec<(usize, usize)> {
    let columns = columns.max(1);
    let mut rows: Vec<Vec<bool>> = Vec::new();
    let place = |is_wide: bool| {
        let span = span(is_wide, columns);
        for row in 0.. {
            if row == rows.len() {
                rows.push(vec![false; columns]);
            }
            let free = (0..=columns - span).find(|column| !rows[row][*column..column + span].contains(&true));
            if let Some(column) = free {
                rows[row][column..column + span].fill(true);
                return (column, row);
            }
        }
        unreachable!("a new row has room for everything")
    };
    wide.into_iter().map(place).collect()
}

/// How many columns a note takes.
pub fn span(is_wide: bool, columns: usize) -> usize {
    if is_wide { columns.min(2) } else { 1 }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;

    #[test]
    fn times_are_short() {
        let at =
            |moment: &str| moment.parse::<jiff::civil::DateTime>().unwrap().to_zoned_datetime(TimeZone::UTC).unwrap();
        let (now, region) = (at("2026-12-26T14:20"), Region::from_locale("nb-NO"));
        let ahead = |moment| short(&at(moment), &now, &region, true);
        assert_eq!(ahead("2026-12-26T16:30"), "16:30");
        assert_eq!(ahead("2026-12-27T00:00"), "midnight");
        assert_eq!(ahead("2026-12-27T01:30"), "01:30");
        assert_eq!(ahead("2026-12-27T18:00"), "tomorrow");
        assert_eq!(ahead("2026-12-30T18:00"), "Wednesday");
        assert_eq!(ahead("2027-01-14T18:00"), "14 Jan");
        let before = |moment| short(&at(moment), &now, &region, false);
        assert_eq!(
            ["2026-12-26T09:05", "2026-12-25T09:05", "2026-12-21T09:05"].map(before),
            ["09:05", "yesterday", "Monday"]
        );
    }

    #[test]
    fn lines_are_counted_by_words() {
        let ten = 10. * LETTER * 10.;
        assert_eq!(lines("at store", ten, 10.), 1);
        assert_eq!(lines("I'm at the store", ten, 10.), 2);
        assert_eq!(lines("one\ntwo", ten, 10.), 2);
        assert_eq!(lines("extraordinarily", ten, 10.), 2);
        assert_eq!(lines("", ten, 10.), 0);
    }

    #[test]
    fn long_texts_begin() {
        assert_eq!(beginning("Short"), None);
        let long = "word ".repeat(400);
        let start = beginning(&long).unwrap();
        assert!(start.ends_with("word…") && start.chars().count() <= LONG + 1);
        let lines = format!("{}\n{}", "a ".repeat(400).trim(), "b ".repeat(900));
        assert!(beginning(&lines).unwrap().ends_with("a…"));
    }

    #[test]
    fn there_are_no_holes() {
        assert_eq!(pack([false, false, false, false], 3), [(0, 0), (1, 0), (2, 0), (0, 1)]);
        // The third one goes next to the wide one that did not fit any more.
        assert_eq!(pack([false, false, true, false], 3), [(0, 0), (1, 0), (0, 1), (2, 0)]);
        assert_eq!(pack([true, true, false], 3), [(0, 0), (0, 1), (2, 0)]);
        assert_eq!(pack([true, false, true], 1), [(0, 0), (0, 1), (0, 2)]);
        assert!(pack([], 3).is_empty());
    }
}
