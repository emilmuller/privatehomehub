//! A change that somebody sees before it happens, with what it would lead to.
//!
//! The hub runs the statements of the AI once and takes them back, which leaves the rows that they would change. On top of
//! these, every part of the hub looks at the home as it would be then, see [`hub_home::Preview`]. No model is asked, so
//! what stands in a preview is what the hub would say afterwards. The rows are kept with the call, and applying them makes
//! exactly the changes that were shown.

use hub_changes::Over;
use hub_home::{Applied, Draft, sql::Trouble};
use hub_notice::Asked;
use hub_protocol::{
    Audience,
    ai::Preview,
    notices::{Notice, Weight},
};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};

use crate::{
    account::{Account, WorksFor},
    clock, notes,
    tools::{Failure, Work},
};

/// Somebody else can change the same in the meantime. Nothing has happened then.
const TRIES: u32 = 4;

/// Every part of the hub asks the database when somebody wants to see one, so not more than this many at the same time.
pub const AT_ONCE: usize = 2;

/// Whoever writes down a whole year that is over, or what happened so many years ago, means it.
const MOST_IN_THE_PAST: usize = 3;
const LONG_AGO: i32 = 3;

/// The kind of what the hub notices about something in the past if it was probably meant to be in another year.
pub const WRONG_YEAR: &str = "wrong_year";

/// The changes that a call would make.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Planned {
    /// Whose database it is.
    pub place: Audience,
    pub draft: Draft,
}

impl Planned {
    /// What the changes would lead to for the person the AI works for, with the times as the AI writes them.
    pub async fn preview(&self, account: &Account) -> Result<Preview, Failure> {
        self.preview_at(account, clock::zone(&account.time_zone().await?), true).await
    }

    /// The same for somebody in this time zone. `clock_24` is whether their clocks count to 24.
    pub async fn preview_at(&self, account: &Account, zone: TimeZone, clock_24: bool) -> Result<Preview, Failure> {
        let homes = account.databases().await?;
        let changed = account.space(self.place).await?.home;
        let _turn = account.hub.previews.acquire().await;
        let shown = hub_home::Preview::new([(&changed, self.draft.clone())]);
        let told = hub_changes::told(&homes, &self.draft, &shown, &zone).await?;
        let today = zone.to_datetime(Timestamp::now()).date();
        let mut preview =
            Preview { things: told.things, more: told.more, audience: Some(self.place), ..Preview::default() };
        // The hub notices things for one person at a time.
        if let WorksFor::Person { user, person } = account.works_for {
            let asked = Asked { user, person, now: Timestamp::now(), zone, clock_24 };
            let difference = account.hub.notices.difference(&asked, &shown, &told.days).await?;
            let shown = |notices: Vec<Notice>| -> Vec<Notice> {
                // It is not the matter yet, so nobody can do anything about it.
                notices.into_iter().map(|notice| Notice { presses: vec![], ..notice }).collect()
            };
            preview.new = shown(difference.new);
            preview.settled = shown(difference.settled);
            preview.is_incomplete = difference.is_incomplete;
        }
        preview.new.extend(in_the_past(&told.over, today));
        Ok(preview)
    }

    /// What would be over already, and which day it is.
    async fn over(&self, account: &Account) -> Result<(Vec<Over>, Date), Failure> {
        let zone = clock::zone(&account.time_zone().await?);
        let changed = account.space(self.place).await?.home;
        let shown = hub_home::Preview::new([(&changed, self.draft.clone())]);
        let told = hub_changes::told(&account.databases().await?, &self.draft, &shown, &zone).await?;
        Ok((told.over, zone.to_datetime(Timestamp::now()).date()))
    }

    /// Makes the changes, all of them or none.
    pub async fn apply(&self, account: &Account) -> Result<Applied, Trouble> {
        let mut tries = 0;
        loop {
            tries += 1;
            match account.space(self.place).await?.home.apply(&self.draft).await.map_err(Trouble::from) {
                Err(trouble) if trouble.can_go_again() && tries < TRIES => {}
                other => return other,
            }
        }
    }

    /// Whether somebody has changed the same since, so that it cannot be applied any more.
    pub async fn is_outdated(&self, account: &Account) -> Result<bool, Trouble> {
        Ok(!account.space(self.place).await?.home.still_fits(&self.draft).await?)
    }
}

/// Holds back a change with the wrong year until the AI has heard about it. Models often get it wrong, and small ones only
/// correct what has not happened yet.
pub async fn before_a_wrong_year(work: &Work, planned: &Planned) -> Result<(), Failure> {
    // For somebody else's app nothing is written down here, so nobody knows what it has heard.
    if work.is_elsewhere() {
        return Ok(());
    }
    let (over, today) = planned.over(&work.account).await?;
    let mut days = String::new();
    let mut is_new = false;
    for one in recently(&over, today) {
        let Some(meant) = probably_meant(one.on, today) else { continue };
        let mark = format!("“{}” on {}", one.name, written(one.on));
        is_new |= !notes::has_heard(work, &mark).await?;
        days += &format!("- {mark}. If you mean {}, do it again with {meant}.\n", written(meant));
        work.has_heard_now(mark);
    }
    if !is_new {
        return Ok(());
    }
    // Without the last sentence, a small model said that it was saved.
    Err(Failure(format!(
        "Nothing is saved yet, because this is in the past:\n{days}If they do mean the past, that is allowed: make the same \
         call again. Only then is it saved."
    )))
}

/// What is over, but not since long ago.
fn recently(over: &[Over], today: Date) -> impl Iterator<Item = &Over> {
    let since = today.saturating_sub(LONG_AGO.years());
    over.iter().filter(move |over| over.on >= since).take(MOST_IN_THE_PAST)
}

/// The same day of the next year if that is nearer. In December, somebody means the next January, but the last November.
fn probably_meant(on: Date, today: Date) -> Option<Date> {
    let mut years = (0..=8).filter_map(|more| Date::new(today.year() + more, on.month(), on.day()).ok());
    years.find(|day| *day >= today).filter(|day| (*day - today).get_days() < (today - on).get_days())
}

fn written(day: Date) -> String {
    day.strftime("%A %-d %B %Y").to_string()
}

/// Says what would be in the past.
fn in_the_past(over: &[Over], today: Date) -> Vec<Notice> {
    let notice = |Over { id, name, on }: &Over| {
        let (kind, question) = match probably_meant(*on, today) {
            Some(day) => (WRONG_YEAR, format!(" Did you mean {}?", written(day))),
            None => ("past", String::new()),
        };
        Notice {
            id: format!("past:{id}"),
            kind: kind.into(),
            icon: "🗓️".into(),
            title: format!("“{name}” is in the past"),
            text: format!("It's on {}.{question}", written(*on)),
            weight: Weight::Matters,
            at: None,
            people: vec![],
            private: false,
            about: None,
            opens: None,
            presses: vec![],
        }
    };
    recently(over, today).map(notice).collect()
}

/// What a change leads to, for the AI. Whatever is private is only told if `may_be_private`.
pub fn consequences(preview: &Preview, may_be_private: bool) -> String {
    let mut text = String::new();
    let mut is_hidden = false;
    for (title, notices) in [("It leads to:", &preview.new), ("It resolves:", &preview.settled)] {
        let told: Vec<&Notice> = notices.iter().filter(|notice| may_be_private || !notice.private).collect();
        is_hidden |= told.len() < notices.len();
        if !told.is_empty() {
            text += &format!("{title}\n");
        }
        for notice in told {
            let between = if notice.text.is_empty() || notice.title.ends_with('?') { " " } else { ": " };
            text += format!("- {}{between}{}", notice.title, notice.text).trim_end();
            text.push('\n');
        }
    }
    if is_hidden {
        text += "Something private is affected as well. The mode try says what it is.\n";
    }
    if preview.is_incomplete {
        text += "Not every part of the hub could say what it leads to, so there may be more.\n";
    }
    text
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn a_wrong_year_is_noticed() {
        let told = |name: &str, on: Date| {
            let over = Over { id: Default::default(), name: name.into(), on };
            let preview = Preview { new: in_the_past(&[over], date(2026, 12, 27)), ..Preview::default() };
            consequences(&preview, false)
        };
        assert_eq!(
            told("Plumber", date(2026, 1, 11)),
            "It leads to:\n- “Plumber” is in the past: It's on Sunday 11 January 2026. Did you mean Monday 11 January 2027?\n"
        );
        assert_eq!(
            told("Flu shot", date(2026, 12, 21)),
            "It leads to:\n- “Flu shot” is in the past: It's on Monday 21 December 2026.\n"
        );
        assert!(told("Dentist", date(2026, 11, 10)).ends_with("It's on Tuesday 10 November 2026.\n"));
        assert!(told("Leap", date(2024, 2, 29)).ends_with("Did you mean Tuesday 29 February 2028?\n"));
        assert_eq!(told("Wedding", date(1985, 6, 8)), "");
    }

    #[test]
    fn what_is_private_is_only_told_where_it_may_be() {
        let notice = |title: &str, private: bool| Notice {
            id: title.into(),
            kind: String::new(),
            icon: String::new(),
            title: title.into(),
            text: String::new(),
            weight: Weight::Note,
            at: None,
            people: vec![],
            private,
            about: None,
            opens: None,
            presses: vec![],
        };
        let preview = Preview {
            new: vec![notice("Nobody can take Leo at 14:00", false), notice("You have a schedule conflict", true)],
            settled: vec![notice("Who takes Leo?", false)],
            ..Preview::default()
        };
        let all = "It leads to:\n- Nobody can take Leo at 14:00\n- You have a schedule conflict\nIt resolves:\n- Who \
                   takes Leo?\n";
        assert_eq!(consequences(&preview, true), all);
        let less = consequences(&preview, false);
        assert!(!less.contains("conflict") && less.contains("Something private"), "{less}");
        assert_eq!(consequences(&Preview::default(), false), "");
    }
}
