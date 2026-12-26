//! Tells people that something they wanted is there now.

use hub_home::Asking;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Audience,
    features::{FeatureRequest, FeatureState},
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{Features, settle};

/// It is no news after that.
const NEWS: SignedDuration = SignedDuration::from_hours(14 * 24);

/// What a press on a notice does.
#[derive(Serialize, Deserialize)]
struct NotYet {
    still_open: Uuid,
    /// To take it back.
    answer: String,
}

impl Lookout for Features {
    fn id(&self) -> &'static str {
        "features"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let kept = self.kept(asking(asked)).await.map_err(|error| error.to_string())?;
            let is_news = |request: &FeatureRequest| {
                let is_recent = request.settled_at.is_some_and(|at| asked.now.duration_since(at) < NEWS);
                request.state == FeatureState::Done && is_recent && is_for(request, asked.person)
            };
            let found = kept.into_iter().filter(|(_, one)| one.found_by_hub && is_news(&one.request));
            Ok(found.map(|(_, one)| notice(one.request)).collect())
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let NotYet { still_open, .. } = serde_json::from_value(with.clone()).map_err(|error| error.to_string())?;
            let opened = self.settle(asking(asked), still_open, FeatureState::Open).await;
            let request = opened.map_err(|error| error.to_string())?;
            Ok(Pressed { said: Some(format!("“{}” is open again", request.title)), back: Some(with.clone()) })
        })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async {
            let NotYet { still_open, answer } =
                serde_json::from_value(with.clone()).map_err(|error| error.to_string())?;
            let (home, _) = self.find(asking(asked), still_open).await.map_err(|error| error.to_string())?;
            settle(&home, still_open, FeatureState::Done, Some(&answer)).await.map_err(|error| error.to_string())
        })
    }
}

fn asking(asked: &Asked) -> Asking {
    Asking { user: asked.user, person: asked.person }
}

/// What everybody can see is only news for those who wanted it.
fn is_for(request: &FeatureRequest, person: Uuid) -> bool {
    let mut wanted_by = request.reasons.iter().filter_map(|reason| reason.person).peekable();
    request.audience == Audience::Private || wanted_by.peek().is_none() || wanted_by.any(|one| one == person)
}

fn notice(request: FeatureRequest) -> Notice {
    let not_yet = NotYet { still_open: request.id, answer: request.answer.clone() };
    let not_yet = serde_json::to_value(not_yet).expect("plain data");
    Notice {
        id: format!("done:{}", request.id),
        kind: "feature-done".into(),
        icon: "✨".into(),
        title: format!("Now available: {}", request.title),
        text: request.answer,
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: request.audience != Audience::Home,
        about: Some(Thing::new(ThingKind::FeatureRequest, request.id)),
        opens: None,
        presses: vec![
            Press { label: "Try it".into(), does: Does::Ask(format!("Show me how this works now: {}", request.title)) },
            Press { label: "Reopen".into(), does: Does::Touch(not_yet) },
        ],
    }
}
