//! What screens have for Home. Every screen of the family with a `glance()`, such as the chores, is offered there.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::front::{HomeKind, HomeSize, HomeThing};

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
    async fn for_home(&self, asked: &Asked) -> Result<Vec<Offer>, ScreenError> {
        let asking = Asking { user: asked.user, person: asked.person };
        let mut glances = self.glances(asking, asked.zone.iana_name()).await?;
        let offers = list(&self.family).await?.into_iter().filter_map(|row| {
            let glance = glances.remove(&row.screen)?;
            let says: Vec<&str> = [&*glance.big, &*glance.small].into_iter().filter(|words| !words.is_empty()).collect();
            let worth = if says.is_empty() { Worth::Little } else { Worth::Usual };
            let offer = Offer::new(HomeThing::new(HomeKind::Screen, row.screen), row.name.clone(), &[HomeSize::Small]);
            Some(offer.facts(says.join(". ")).worth(worth, says.first().copied().unwrap_or(&row.name)))
        });
        Ok(offers.collect())
    }
}
