//! What screens have for Home: the widgets that a screen of the family brings, such as one for each list, or else what its
//! `glance()` says, such as how many chores are left.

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

/// Of a widget that a screen draws itself.
const OWN_SIZES: &[HomeSize] = &[HomeSize::Medium, HomeSize::Small, HomeSize::Large];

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
        let zone = asked.zone.iana_name();
        let (mut glances, widgets) = tokio::try_join!(self.glances(asking, zone), self.widgets(asking, zone))?;
        let mut offers = Vec::new();
        for row in list(&self.family).await? {
            let glance = glances.remove(&row.screen);
            let says: Vec<&str> = glance.iter().flat_map(|glance| [&*glance.big, &*glance.small]).collect();
            let says: Vec<&str> = says.into_iter().filter(|words| !words.is_empty()).collect();
            let mut has_own = false;
            // Anybody in the room can look at Home, and only the family's are for everyone.
            for widget in widgets.iter().filter(|widget| widget.screen == row.screen) {
                has_own = true;
                let facts = [&[&*widget.about], &*says].concat().join(". ");
                let offer = Offer::new(HomeThing::of_widget(row.screen, &widget.id), &widget.name, OWN_SIZES);
                offers.push(offer.facts(facts).worth(Worth::Usual, says.first().copied().unwrap_or(&widget.name)));
            }
            if has_own || glance.is_none() {
                continue;
            }
            let worth = if says.is_empty() { Worth::Little } else { Worth::Usual };
            // What it puts into the calendar can be listed, such as the chores that are left.
            let sizes: &[HomeSize] =
                if row.brings().calendar { &[HomeSize::Small, HomeSize::Medium] } else { &[HomeSize::Small] };
            let offer = Offer::new(HomeThing::new(HomeKind::Screen, row.screen), row.name.clone(), sizes);
            offers.push(offer.facts(says.join(". ")).worth(worth, says.first().copied().unwrap_or(&row.name)));
        }
        Ok(offers)
    }
}
