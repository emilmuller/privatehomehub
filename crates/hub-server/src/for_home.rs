//! What Home can show that no other part of the hub knows about: what is left to set up, and the earth.

use hub_front::{Offer, Offers, Worth};
use hub_home::Home;
use hub_notice::{Answer, Asked};
use hub_protocol::front::{HomeKind, HomeSize, HomeThing};
use hub_vault::Vault;

pub struct SetUp {
    pub home: Home,
    pub vault: Vault,
}

impl Offers for SetUp {
    fn name(&self) -> &'static str {
        "set_up"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async { self.left(asked).await.map_err(|error| format!("{error:#}")) })
    }
}

impl SetUp {
    async fn left(&self, asked: &Asked) -> anyhow::Result<Vec<Offer>> {
        if !self.vault.in_charge().await?.iter().any(|(user, _)| *user == asked.user) {
            return Ok(vec![]);
        }
        let left = |id: &str, name: &str, why: &str| {
            let offer = Offer::new(HomeThing::new(HomeKind::SetUp, id), name, &[HomeSize::Medium]);
            offer.facts(why).worth(Worth::Useful, why)
        };
        let mut offers = Vec::new();
        // The hub works without it, but much of what it says about the day only fits once it knows.
        if self.home.location().await?.is_none() {
            offers.push(left("location", "Set your home's location", "For weather, sunrise and holidays"));
        }
        if self.home.people().await?.len() == 1 {
            offers.push(left("family", "Invite your family", "You're the only one here"));
        }
        Ok(offers)
    }
}

/// The earth from space, for behind everything else as long as there is no photo. The apps draw it.
pub struct Earth;

impl Offers for Earth {
    fn name(&self) -> &'static str {
        "earth"
    }

    fn offers<'a>(&'a self, _: &'a Asked) -> Answer<'a, Vec<Offer>> {
        let offer = Offer::new(HomeKind::Earth, "Earth", &[HomeSize::Background]);
        let offer = offer.facts("The earth from space, as it looks right now");
        Box::pin(async { Ok(vec![offer.worth(Worth::Little, "Shown when there's no photo")]) })
    }
}
