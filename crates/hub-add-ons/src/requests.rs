//! What homes would like to have from each other: a feature request goes to another home, where somebody may have built it
//! already or can have it built. The page comes back as an add-on.
//!
//! It waits here and not among the feature requests of the home, because the assistant reads those as something that people
//! at home want. What another home wrote is only information.

use axum::http::StatusCode;
use hub_home::Asking;
use hub_homes::{FromHome, Homes, Parcel};
use hub_protocol::{
    add_ons::{ADD_ONS, HomeRequest, HomeRequests, Recipient, SendHomeRequest},
    features::EditFeature,
};
use hub_web::{ApiError, Body};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{AddOns, AddOnsError, Result};

/// So many of one home are kept.
const MOST: i64 = 50;

/// What goes from home to home.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SentRequest {
    /// The same for every version of its text.
    id: Uuid,
    title: String,
    #[serde(default)]
    missing: String,
    #[serde(default)]
    idea: String,
}

#[derive(FromRow)]
struct Requested {
    id: Uuid,
    home_name: String,
    title: String,
    missing: String,
    idea: String,
    at: SqlTimestamp,
}

/// Only what people can read, and no more than they would write.
fn plain(text: &str, most: usize) -> String {
    let text: String = text.chars().filter(|c| !c.is_control() || *c == '\n').take(most).collect();
    text.trim().to_owned()
}

impl SentRequest {
    /// Nothing if there is no title.
    fn checked(self) -> Option<Self> {
        let title = plain(&self.title.replace('\n', " "), EditFeature::LONGEST_TITLE);
        let [missing, idea] = [&self.missing, &self.idea].map(|text| plain(text, EditFeature::LONGEST_TEXT));
        (!title.is_empty()).then_some(Self { id: self.id, title, missing, idea })
    }
}

/// The homes that something can go to.
pub(crate) fn recipients(homes: &Homes) -> Vec<Recipient> {
    let to = |home: FromHome| Recipient { can_take_it: homes.knows(home.id, ADD_ONS), id: home.id, name: home.name };
    homes.connected().into_iter().map(to).collect()
}

impl AddOns {
    /// What nobody here has dismissed, the latest first.
    pub async fn requests(&self) -> Result<HomeRequests> {
        let query =
            "select id, home_name, title, missing, idea, at from requested where dismissed_at is null order by at desc";
        let arrived: Vec<Requested> = sqlx::query_as(query).fetch_all(self.pool()).await?;
        let arrived = arrived.into_iter().map(|one| HomeRequest {
            id: one.id,
            from: one.home_name,
            title: one.title,
            missing: one.missing,
            idea: one.idea,
            at: one.at.to_jiff(),
        });
        Ok(HomeRequests {
            arrived: arrived.collect(),
            to: recipients(&self.0.setup.homes),
            private: self.0.setup.features.private_words().await?,
        })
    }

    /// Sends what somebody has read, once the other home can be reached.
    pub async fn send_request(&self, me: Asking, this: SendHomeRequest) -> Result<()> {
        let SendHomeRequest { home, request, title, missing, idea } = this;
        let homes = &self.0.setup.homes;
        let to = recipients(homes).into_iter().find(|known| known.id == home);
        let Some(to) = to else { return Err(AddOnsError::Refused("This home isn't connected any more".into())) };
        if !to.can_take_it {
            return Err(AddOnsError::Refused(format!("{} needs a newer version of the hub", to.name)));
        }
        let sent = SentRequest { id: request, title, missing, idea }.checked();
        let sent = sent.ok_or_else(|| AddOnsError::Refused("Enter a title".into()))?;
        homes.post_later(home, "/add-ons/requests", &sent).await?;
        homes.sent(me.user, [home], &Parcel::FeatureRequest { title: sent.title });
        Ok(())
    }

    /// Whether anybody here wants to see it any longer.
    pub async fn dismiss_request(&self, id: Uuid, is_dismissed: bool) -> Result<()> {
        let query = "update requested set dismissed_at = case when $2 then now() end where id = $1";
        if sqlx::query(query).bind(id).bind(is_dismissed).execute(self.pool()).await?.rows_affected() == 0 {
            return Err(AddOnsError::NotFound);
        }
        self.tell();
        Ok(())
    }

    /// The same one can arrive twice. It is only news again when it says something else.
    async fn requested(&self, home: &FromHome, sent: SentRequest) -> Result<()> {
        let query = "insert into requested as known (home, home_name, request, title, missing, idea)
            values ($1, $2, $3, $4, $5, $6)
            on conflict (home, request) do update set home_name = excluded.home_name, title = excluded.title,
                missing = excluded.missing, idea = excluded.idea, at = now(), dismissed_at = null
            where (known.title, known.missing, known.idea) <> (excluded.title, excluded.missing, excluded.idea)";
        let new = sqlx::query(query)
            .bind(home.id)
            .bind(&home.name)
            .bind(sent.id)
            .bind(sent.title)
            .bind(sent.missing)
            .bind(sent.idea);
        if new.execute(self.pool()).await?.rows_affected() == 0 {
            return Ok(());
        }
        let too_many = "delete from requested where id in
            (select id from requested where home = $1 order by at desc offset $2)";
        sqlx::query(too_many).bind(home.id).bind(MOST).execute(self.pool()).await?;
        self.tell();
        Ok(())
    }
}

pub(crate) async fn arrive(
    axum::extract::State(add_ons): axum::extract::State<AddOns>,
    home: FromHome,
    Body(sent): Body<SentRequest>,
) -> Result<StatusCode, ApiError> {
    let sent = sent.checked().ok_or_else(|| ApiError::bad_request("a request needs a title"))?;
    add_ons.requested(&home, sent).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_another_home_wrote_is_only_text() {
        let sent = |title: &str, missing: &str| {
            SentRequest { title: title.into(), missing: missing.into(), ..SentRequest::default() }.checked()
        };
        let checked = sent(" Print the\nweek\u{7} ", "On paper.\nFor the fridge.\u{1b}[31m").unwrap();
        assert_eq!(
            (checked.title.as_str(), checked.missing.as_str()),
            ("Print the week", "On paper.\nFor the fridge.[31m")
        );
        assert_eq!(sent(" \n", "Nothing"), None);
        assert_eq!(sent(&"a".repeat(5000), "").unwrap().title.len(), EditFeature::LONGEST_TITLE);
    }
}
