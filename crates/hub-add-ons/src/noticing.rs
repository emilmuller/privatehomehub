//! Tells those who take care of the hub that another home has sent something.

use hub_home::Asking;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight};
use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::AddOns;

/// It stays in the settings after that.
const NEWS: SignedDuration = SignedDuration::from_hours(14 * 24);

/// What a press on a notice does.
#[derive(Serialize, Deserialize)]
struct Declined {
    decline: Uuid,
}

impl Lookout for AddOns {
    fn id(&self) -> &'static str {
        "add-ons"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            if !(self.0.setup.is_owner)(asked.user).await {
                return Ok(vec![]);
            }
            let me = Asking { user: asked.user, person: asked.person };
            let arrived = self.all(me).await.map_err(|error| error.to_string())?.arrived;
            let is_news = arrived.into_iter().filter(|one| asked.now.duration_since(one.at) < NEWS);
            Ok(is_news.filter(|one| one.trial.is_none()).map(notice).collect())
        })
    }

    fn press<'a>(&'a self, _: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let Declined { decline } = serde_json::from_value(with.clone()).map_err(|error| error.to_string())?;
            self.decline(decline).await.map_err(|error| error.to_string())?;
            Ok(Pressed { said: Some("Add-on declined".into()), back: None })
        })
    }
}

fn notice(one: hub_protocol::add_ons::Arrived) -> Notice {
    let decline = serde_json::to_value(Declined { decline: one.id }).expect("plain data");
    let title = match &one.updates {
        Some(_) => format!("New version of “{}” from {}", one.name, one.from),
        None => format!("{} sent you the page “{}”", one.from, one.name),
    };
    Notice {
        id: format!("arrived:{}", one.id),
        kind: "arrived".into(),
        icon: "puzzle".into(),
        title,
        text: if one.note.is_empty() { one.about } else { format!("“{}”", one.note) },
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: false,
        about: Some(Thing::new(ThingKind::AddOn, one.id)),
        opens: None,
        presses: vec![Press { label: "Decline".into(), does: Does::Touch(decline) }],
    }
}
