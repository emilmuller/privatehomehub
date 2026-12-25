//! The photo that Home can show. It is one thing among all others there.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    Audience,
    front::{HomeKind, HomeSize},
};
use jiff::ToSpan;

use crate::{Files, Result};

/// The same as in [`home_photos`](crate::home_photos), which chooses the photo itself.
const AROUND: i64 = 3;

impl Offers for Files {
    fn name(&self) -> &'static str {
        "photos"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async { Ok(self.for_home(asked).await.map_err(|error| error.to_string())?.into_iter().collect()) })
    }
}

impl Files {
    async fn for_home(&self, asked: &Asked) -> Result<Option<Offer>> {
        let viewer = self.viewer(asked.user, asked.person, false).await?;
        let offer = Offer::new(HomeKind::Photo, "Photo", &[HomeSize::Background, HomeSize::Medium, HomeSize::Large]);
        if let Some((_, at)) = self.kept_on_home(viewer.user).await? {
            let offer = offer.chosen_at(Some(at)).facts("A photo that they chose");
            return Ok(Some(offer.worth(Worth::Usual, "You chose this photo")));
        }
        let today = asked.today();
        let days: Vec<String> =
            (-AROUND..=AROUND).map(|days| today.saturating_add(days.days()).strftime("%m%d").to_string()).collect();
        // Whether there is any, and whether there are some from these days of an earlier year.
        let (is_any, is_from_earlier): (bool, bool) = sqlx::query_as(
            "with there as (select taken_at from items i where i.audience = $1 and i.kind = 'photo' and i.trashed_at is null
                              and i.sort is null and exists (select from previews p where p.source = i.blob)
                              and not exists (select from never_on_home n where n.user_id = $2 and n.item = i.id))
             select exists (select from there),
                    exists (select from there where to_char(taken_at, 'MMDD') = any($3) and extract(year from taken_at) < $4)",
        )
        .bind(viewer.audience(Audience::Home)?)
        .bind(viewer.user)
        .bind(days)
        .bind(i32::from(today.year()))
        .fetch_one(&self.0.pool)
        .await?;
        let (worth, why) = match is_from_earlier {
            true => (Worth::Useful, "There are photos from this week in earlier years"),
            false => (Worth::Usual, "One of your best photos"),
        };
        Ok(is_any.then(|| offer.facts(why).worth(worth, why)))
    }
}
