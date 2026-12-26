//! What is behind Home, and a photo as one thing among all others there.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    Audience,
    background::Background,
    front::{HomeKind, HomeSize},
};
use jiff::{ToSpan, civil::Date};

use crate::{Files, Result, Viewer};

/// The same as in [`home_photos`](crate::home_photos), which chooses the photo itself.
const AROUND: i64 = 3;

impl Offers for Files {
    fn name(&self) -> &'static str {
        "photos"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async { self.for_home(asked).await.map_err(|error| error.to_string()) })
    }
}

impl Files {
    async fn for_home(&self, asked: &Asked) -> Result<Vec<Offer>> {
        let viewer = self.viewer(asked.user, asked.person, false).await?;
        let (background, since) = self.background_since(viewer.user).await?;
        let behind = |worth, why: &str, facts: &str| {
            let offer = Offer::new(HomeKind::Background, "Background", &[HomeSize::Background]);
            offer.chosen_at(since).facts(facts).worth(worth, why)
        };
        let photo = Offer::new(HomeKind::Photo, "Photos", &[HomeSize::Medium, HomeSize::Large]);
        let kept = self.kept_on_home(viewer.user).await?.map(|(_, at)| {
            photo
                .clone()
                .chosen_at(Some(at))
                .facts("A photo that they chose")
                .worth(Worth::Usual, "You chose this photo")
        });
        let best = self.best_photo(&viewer, asked.today()).await?;
        // One photo is enough, unless they keep one themselves or always want to see the widget.
        let mut spare = photo.clone().facts("There is a photo in the background already").worth(Worth::Little, "");
        spare.is_told = true;
        let (behind, photo) = match (background, best) {
            (Background::Scene(scene), best) => {
                let photo = best.map(|(worth, why)| photo.facts(why).worth(worth, why));
                (behind(Worth::Usual, "You chose this background", scene.about()), photo)
            }
            (Background::Photo(_), _) => {
                (behind(Worth::Usual, "You chose this background", "A photo that they chose"), Some(spare))
            }
            (Background::PhotoOfTheDay, Some((worth, why))) => (behind(worth, why, why), Some(spare)),
            (Background::PhotoOfTheDay, None) => (
                behind(Worth::Little, "Shown when there's no photo", "The earth from space, as it looks right now"),
                None,
            ),
        };
        Ok([Some(behind), kept.or(photo)].into_iter().flatten().collect())
    }

    /// Whether there are photos that everyone at home may see, and what is worth a look about them.
    async fn best_photo(&self, viewer: &Viewer, today: Date) -> Result<Option<(Worth, &'static str)>> {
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
        let best = match is_from_earlier {
            true => (Worth::Useful, "There are photos from this week in earlier years"),
            false => (Worth::Usual, "One of your best photos"),
        };
        Ok(is_any.then_some(best))
    }
}
