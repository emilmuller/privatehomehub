//! What is left to set up before the hub can do all that it could. Whoever is in charge sees it next to everything else that
//! needs somebody, until it is done or they don't want to hear of it.

use hub_home::Home;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::notices::{Notice, Thing, ThingKind, Weight};
use hub_vault::Vault;

pub struct SetUp {
    pub home: Home,
    pub vault: Vault,
}

impl Lookout for SetUp {
    fn id(&self) -> &'static str {
        "set-up"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.left(asked).await.map_err(|error| format!("{error:#}")) })
    }
}

impl SetUp {
    async fn left(&self, asked: &Asked) -> anyhow::Result<Vec<Notice>> {
        if !self.vault.in_charge().await?.iter().any(|(user, _)| *user == asked.user) {
            return Ok(vec![]);
        }
        let mut left = Vec::new();
        // The hub works without it, but much of what it says about the day only fits once it knows.
        if self.home.location().await?.is_none() {
            left.push(notice("location", "📍", "Set your home's location", "For weather, sunrise and holidays"));
        }
        if self.home.people().await?.len() == 1 {
            left.push(notice("family", "👋", "Invite your family", "You're the only one here"));
        }
        Ok(left)
    }
}

/// `id` is what the app opens, see [`ThingKind::SetUp`].
fn notice(id: &str, icon: &str, title: &str, text: &str) -> Notice {
    Notice {
        id: id.into(),
        kind: id.into(),
        icon: icon.into(),
        title: title.into(),
        text: text.into(),
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: Some(Thing::new(ThingKind::SetUp, id)),
        presses: vec![],
    }
}
