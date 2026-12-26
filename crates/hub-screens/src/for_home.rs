//! What screens have for Home. Every screen of the family with a `glance()`, such as the chores, is offered there.

use std::collections::HashSet;

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    Audience,
    customize::SCREEN,
    front::{HomeKind, HomeSize, HomeThing},
};
use uuid::Uuid;

use crate::{Asking, ScreenError, Screens, list};

impl Offers for Screens {
    fn name(&self) -> &'static str {
        "screens"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async { self.for_home(asked).await.map_err(|error| error.to_string()) })
    }
}

impl Screens {
    /// The pages that have nothing on Home, because somebody has hidden them or a screen of the family stands in for them.
    pub async fn left_out(&self, user: Uuid, person: Uuid) -> Result<HashSet<String>, ScreenError> {
        let asking = Asking { user, person };
        let (arrangement, screens) = tokio::try_join!(self.arrangement(asking), self.list(asking))?;
        let mut left_out: HashSet<String> = arrangement.hidden().map(str::to_owned).collect();
        for screen in screens.into_iter().filter(|screen| screen.audience == Audience::Home) {
            let Some(page) = screen.replaces else { continue };
            // It is hidden together with the page that it stands in for.
            if !left_out.insert(page) {
                left_out.insert(format!("{SCREEN}{}", screen.id));
            }
        }
        Ok(left_out)
    }

    async fn for_home(&self, asked: &Asked) -> Result<Vec<Offer>, ScreenError> {
        let asking = Asking { user: asked.user, person: asked.person };
        let mut glances = self.glances(asking, asked.zone.iana_name()).await?;
        let offers = list(&self.family).await?.into_iter().filter_map(|row| {
            let glance = glances.remove(&row.screen)?;
            let says: Vec<&str> =
                [&*glance.big, &*glance.small].into_iter().filter(|words| !words.is_empty()).collect();
            let worth = if says.is_empty() { Worth::Little } else { Worth::Usual };
            // What it puts into the calendar can be listed, such as the chores that are left.
            let sizes: &[HomeSize] =
                if row.brings().calendar { &[HomeSize::Small, HomeSize::Medium] } else { &[HomeSize::Small] };
            let offer = Offer::new(HomeThing::new(HomeKind::Screen, row.screen), row.name.clone(), sizes);
            Some(offer.facts(says.join(". ")).worth(worth, says.first().copied().unwrap_or(&row.name)))
        });
        Ok(offers.collect())
    }
}
