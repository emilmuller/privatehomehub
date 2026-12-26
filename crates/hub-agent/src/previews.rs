//! A change that somebody sees before it happens, with what it would lead to.
//!
//! The hub runs the statements of the AI once and takes them back, which leaves the rows that they would change. On top of
//! these, every part of the hub looks at the home as it would be then, see [`hub_home::Preview`]. No model is asked, so
//! what stands in a preview is what the hub would say afterwards. The rows are kept with the call, and applying them makes
//! exactly the changes that were shown.

use hub_home::{Applied, Draft, sql::Trouble};
use hub_notice::Asked;
use hub_protocol::{Audience, ai::Preview, notices::Notice};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};

use crate::{
    account::{Account, WorksFor},
    clock,
    tools::Failure,
};

/// While a restore point is made, everybody is disconnected for a moment. Nothing has happened then.
const TRIES: u32 = 4;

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
        let mut homes = vec![(Audience::Home, account.home.home.clone())];
        if !matches!(account.works_for, WorksFor::Home) {
            homes.push((Audience::Private, account.private.home.clone()));
        }
        for group in account.groups.all() {
            homes.push((Audience::Circle(group.id), account.groups.open(group.id).await?.home));
        }
        let changed = account.space(self.place).await?.home;
        let shown = hub_home::Preview::new([(&changed, self.draft.clone())]);
        let told = hub_changes::told(&homes, &self.draft, &shown, &zone).await?;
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
        Ok(preview)
    }

    /// Makes the changes, all of them or none.
    pub async fn apply(&self, account: &Account) -> Result<Applied, Trouble> {
        let mut tries = 0;
        loop {
            tries += 1;
            match account.space(self.place).await?.home.apply(&self.draft).await.map_err(Trouble::from) {
                Err(trouble) if trouble.is_disconnect() && tries < TRIES => {}
                other => return other,
            }
        }
    }

    /// Whether somebody has changed the same since, so that it cannot be applied any more.
    pub async fn is_outdated(&self, account: &Account) -> Result<bool, Trouble> {
        Ok(!account.space(self.place).await?.home.still_fits(&self.draft).await?)
    }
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
            text += format!("- {} {}", notice.title, notice.text).trim_end();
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
    use hub_protocol::notices::Weight;

    use super::*;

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
