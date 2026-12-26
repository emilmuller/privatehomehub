//! Tells those who take care of the hub that another home has sent a page, or would like to have one.

use hub_home::Asking;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::AddOns;

/// It stays in the settings after that.
const NEWS: SignedDuration = SignedDuration::from_hours(14 * 24);

/// What a press on a notice does.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Touch {
    Decline(Uuid),
    Dismiss(Uuid),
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
            let requests = self.requests().await.map_err(|error| error.to_string())?.arrived;
            let is_news = |at: Timestamp| asked.now.duration_since(at) < NEWS;
            let pages = arrived.into_iter().filter(|one| one.trial.is_none() && is_news(one.at)).map(notice);
            Ok(pages.chain(requests.into_iter().filter(|one| is_news(one.at)).map(requested)).collect())
        })
    }

    fn press<'a>(&'a self, _: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let (done, said) = match serde_json::from_value(with.clone()).map_err(|error| error.to_string())? {
                Touch::Decline(id) => (self.decline(id).await, "Add-on declined"),
                Touch::Dismiss(id) => (self.dismiss_request(id, true).await, "Request dismissed"),
            };
            done.map_err(|error| error.to_string())?;
            Ok(Pressed { said: Some(said.into()), back: None })
        })
    }
}

fn notice(one: hub_protocol::add_ons::Arrived) -> Notice {
    let decline = serde_json::to_value(Touch::Decline(one.id)).expect("plain data");
    let title = match &one.updates {
        Some(_) => format!("New version of “{}” from {}", one.name, one.from),
        None => format!("{} sent you the page “{}”", one.from, one.name),
    };
    Notice {
        id: format!("arrived:{}", one.id),
        kind: "arrived".into(),
        icon: "🧩".into(),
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

fn requested(one: hub_protocol::add_ons::HomeRequest) -> Notice {
    let dismiss = serde_json::to_value(Touch::Dismiss(one.id)).expect("plain data");
    Notice {
        id: format!("requested:{}", one.id),
        kind: "requested".into(),
        icon: "💡".into(),
        title: format!("Feature request from {}", one.from),
        text: one.title,
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: false,
        about: Some(Thing::new(ThingKind::HomeRequest, one.id)),
        opens: None,
        presses: vec![Press { label: "Dismiss".into(), does: Does::Touch(dismiss) }],
    }
}
