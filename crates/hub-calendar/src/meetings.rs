//! When the meetings are that people planned in their calendars, so that the links to them work at the right time.

use std::collections::{HashMap, HashSet};

use hub_dates::expand;
use hub_protocol::{
    calendar::{Audience, EventStatus},
    meet::OpenTime,
};
use jiff::{SignedDuration, Timestamp, civil::DateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    Calendars, Result,
    store::{Row, Store},
};

/// Guests can come a little early, and a meeting can last longer than planned.
const BEFORE: SignedDuration = SignedDuration::from_mins(15);
const AFTER: SignedDuration = SignedDuration::from_hours(2);
/// How far ahead to look at events that repeat. Whoever asks does so again long before that.
const AHEAD: SignedDuration = SignedDuration::from_hours(400 * 24);
const MOST: usize = 500;

impl Calendars {
    /// The chats with meetings, and when those are: in the calendars of the family, or in the private ones of somebody.
    /// `None` if nobody has used those since the hub started, because then nothing can have changed there.
    pub async fn meetings(&self, whose: Option<Uuid>) -> Result<Option<Vec<(Uuid, Vec<OpenTime>)>>> {
        let store = match whose {
            None => Store::open(self.family.clone(), Audience::Family).await?,
            Some(user) => match self.private.if_open(user) {
                Some(private) => Store::open(private.home, Audience::OnlyMe).await?,
                None => return Ok(None),
            },
        };
        let mut meetings: Vec<_> = times(&store.with_meetings().await?, Timestamp::now()).into_iter().collect();
        meetings.sort_unstable_by_key(|(chat, _)| *chat);
        Ok(Some(meetings))
    }
}

fn times(rows: &[Row], now: Timestamp) -> HashMap<Uuid, Vec<OpenTime>> {
    let replaced: HashSet<(Uuid, DateTime)> = rows.iter().filter_map(|row| row.series_id.zip(row.original)).collect();
    let mut meetings: HashMap<Uuid, Vec<OpenTime>> = HashMap::new();
    for row in rows {
        let Some(chat) = row.meeting.filter(|_| row.status != EventStatus::Cancelled) else { continue };
        let times = meetings.entry(chat).or_default();
        let found = expand(&row.when(), row.repeat.as_ref(), now - AFTER, now + AHEAD, &TimeZone::system());
        let found = found.unwrap_or_else(|error| {
            tracing::warn!("Nobody knows when a meeting is: {error}");
            Vec::new()
        });
        let found = found.into_iter().filter(|it| {
            row.repeat.is_none() || !(row.skipped.contains(&it.original) || replaced.contains(&(row.id, it.original)))
        });
        times.extend(found.map(|it| OpenTime { opens: it.starts_at - BEFORE, closes: it.ends_at + AFTER }));
    }
    for times in meetings.values_mut() {
        times.sort_unstable_by_key(|time| time.opens);
        times.truncate(MOST);
    }
    meetings
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::{EventDetails, Repeat, When};
    use jiff::civil::date;

    use super::*;

    fn row(day: i8, repeat: Option<&str>, meeting: Uuid) -> Row {
        let start = date(2027, 5, day).at(15, 0, 0, 0);
        let when =
            When::Times { start, end: start.date().at(16, 0, 0, 0), time_zone: "UTC".into(), end_time_zone: None };
        let details = serde_json::json!({
            "calendar": Uuid::nil(), "title": "Talk", "when": when, "meeting": meeting,
            "repeat": repeat.map(|rule| Repeat::Rule { rule: rule.into() }),
        });
        Row::new(serde_json::from_value::<EventDetails>(details).unwrap(), None)
    }

    #[test]
    fn links_work_around_every_meeting() {
        let (weekly, once) = (Uuid::now_v7(), Uuid::now_v7());
        let mut series = row(3, Some("FREQ=WEEKLY;COUNT=4"), weekly);
        series.skipped = vec![date(2027, 5, 10).at(15, 0, 0, 0)];
        let mut moved = row(18, None, weekly);
        (moved.series_id, moved.original) = (Some(series.id), Some(date(2027, 5, 17).at(15, 0, 0, 0)));
        let mut cancelled = row(5, None, once);
        cancelled.status = EventStatus::Cancelled;
        let now = "2027-05-01T00:00:00Z".parse().unwrap();
        let found = times(&[series, moved, cancelled], now);
        let opens: Vec<String> = found[&weekly].iter().map(|time| time.opens.to_string()).collect();
        assert_eq!(opens, ["2027-05-03T14:45:00Z", "2027-05-18T14:45:00Z", "2027-05-24T14:45:00Z"]);
        assert_eq!(found[&weekly][0].closes.to_string(), "2027-05-03T18:00:00Z");
        assert!(!found.contains_key(&once));
        // One that is over by now is not worth keeping, but one that is still going on is.
        let later = "2027-05-03T17:30:00Z".parse().unwrap();
        assert_eq!(times(&[row(3, None, once)], later)[&once].len(), 1);
    }
}
