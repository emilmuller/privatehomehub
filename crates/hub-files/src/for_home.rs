//! The photo that Home can show. It is one thing among all others there.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    HomeShows, Space,
    front::{HomeKind, HomeSize},
};
use jiff::{ToSpan, civil::Date};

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
        if self.home_choice(&viewer).await?.shows != HomeShows::Mix {
            return Ok(Some(offer.facts("Photos that they chose").worth(Worth::Usual, "You chose photos for Home")));
        }
        let today = asked.today();
        let days: Vec<String> = (-AROUND..=AROUND)
            .map(|days| today.saturating_add(days.days()).strftime("%m%d").to_string())
            .collect();
        // Whether there is any, and from which years there are some of these days.
        let (is_any, years): (bool, Vec<i32>) = sqlx::query_as(
            "with there as (select taken_at from items i where i.audience = $1 and i.kind = 'photo' and i.trashed_at is null
                              and i.sort is null and exists (select from previews p where p.source = i.blob)
                              and not exists (select from never_on_home n where n.user_id = $2 and n.item = i.id))
             select exists (select from there),
                    array(select distinct extract(year from taken_at)::int from there
                          where to_char(taken_at, 'MMDD') = any($3))",
        )
        .bind(viewer.audience(Space::Household))
        .bind(viewer.user)
        .bind(days)
        .fetch_one(&self.0.pool)
        .await?;
        let (worth, why) = match years_ago(&years, today) {
            Some(1) => (Worth::Useful, "A photo from this week 1 year ago".to_owned()),
            Some(years) => (Worth::Useful, format!("A photo from this week {years} years ago")),
            None => (Worth::Usual, "One of your best photos".into()),
        };
        Ok(is_any.then(|| offer.facts(why.clone()).worth(worth, why)))
    }
}

/// The nearest year before this one.
fn years_ago(years: &[i32], today: Date) -> Option<i32> {
    years.iter().map(|year| i32::from(today.year()) - year).filter(|years| *years > 0).min()
}
