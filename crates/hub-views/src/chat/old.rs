//! The lines of a chat that somebody brought along from another app.

use jiff::{Timestamp, civil::Date, tz::TimeZone};

use super::{SAME_BREATH, is_same_day};

/// Messages are numbered from the beginning of the chat, however many of them are open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OldRow {
    Beginning,
    Day(Date),
    /// What the other app said itself.
    Notice(usize),
    Said {
        number: usize,
        opens: bool,
        closes: bool,
    },
}

/// `messages` are when each was written and by whom, where nobody is the other app itself. There are `before` more that
/// are not open yet, or none if it `is_whole`.
pub fn old_rows(
    messages: impl IntoIterator<Item = (Timestamp, Option<usize>)>,
    before: usize,
    is_whole: bool,
    zone: &TimeZone,
) -> Vec<OldRow> {
    let messages: Vec<_> = messages.into_iter().collect();
    let mut rows = Vec::with_capacity(messages.len() + messages.len() / 8);
    if is_whole {
        rows.push(OldRow::Beginning);
    }
    let together = |a: &(Timestamp, Option<usize>), b: &(Timestamp, Option<usize>)| {
        a.1 == b.1 && is_same_day(a.0, b.0, zone) && b.0.duration_since(a.0) < SAME_BREATH
    };
    let mut day = None;
    for (at, message) in messages.iter().enumerate() {
        let number = before + at;
        let date = message.0.to_zoned_datetime(zone.clone()).date();
        if day.replace(date) != Some(date) {
            rows.push(OldRow::Day(date));
        }
        if message.1.is_none() {
            rows.push(OldRow::Notice(number));
            continue;
        }
        let opens = !at.checked_sub(1).is_some_and(|other| together(&messages[other], message));
        let closes = !messages.get(at + 1).is_some_and(|other| together(message, other));
        rows.push(OldRow::Said { number, opens, closes });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opening an earlier page changes nothing further down than the seam, so what people look at stays in place.
    #[test]
    fn earlier_pages_only_change_the_seam() {
        let all = [
            ("2024-05-01T10:00:00Z", None),
            ("2024-05-01T10:01:00Z", Some(0)),
            ("2024-05-02T10:00:00Z", Some(0)),
            ("2024-05-02T10:01:00Z", Some(0)),
            ("2024-05-02T10:02:00Z", Some(1)),
        ]
        .map(|(at, from)| (at.parse().unwrap(), from));
        let said = |number, opens, closes| OldRow::Said { number, opens, closes };
        let day = |day| OldRow::Day(Date::new(2024, 5, day).unwrap());
        let end = old_rows(all[3..].iter().copied(), 3, false, &TimeZone::UTC);
        assert_eq!(end, [day(2), said(3, true, true), said(4, true, true)]);
        let whole = old_rows(all, 0, true, &TimeZone::UTC);
        let expected = [
            OldRow::Beginning,
            day(1),
            OldRow::Notice(0),
            said(1, true, true),
            day(2),
            said(2, true, false),
            said(3, false, true),
            said(4, true, true),
        ];
        assert_eq!(whole, expected);
    }
}
