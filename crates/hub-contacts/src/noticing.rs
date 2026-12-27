//! Says whom everyone at home can see since the time when that was so for everybody whom somebody added.

use hub_home::Asking;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Audience,
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{Contacts, Result, store::Store};

/// What brings back who could see them.
#[derive(Serialize, Deserialize)]
struct Hidden {
    contacts: Vec<Uuid>,
}

impl Contacts {
    async fn added_openly(&self, person: Uuid) -> Result<Vec<Uuid>> {
        Store::open(self.family.clone(), Audience::Home).await?.added_openly(person).await
    }

    async fn show_all(&self, asked: &Asked, contacts: &[Uuid], audience: Audience) -> Result<()> {
        for id in contacts {
            self.show_to(Asking { user: asked.user, person: asked.person }, *id, audience).await?;
        }
        Ok(())
    }
}

impl Lookout for Contacts {
    fn id(&self) -> &'static str {
        "contacts"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let open = self.added_openly(asked.person).await.map_err(|error| error.to_string())?;
            let title = match open.len() {
                0 => return Ok(vec![]),
                1 => "Everyone at home can see someone you added earlier".into(),
                many => format!("Everyone at home can see {many} people you added earlier"),
            };
            Ok(vec![Notice {
                id: "earlier".into(),
                kind: "earlier".into(),
                icon: "📇".into(),
                title,
                text: "People you add now are only visible to you until you share them.".into(),
                weight: Weight::Note,
                at: None,
                people: vec![],
                private: false,
                about: None,
                opens: Some(Thing::new(ThingKind::Contacts, "")),
                presses: vec![Press { label: "Make private".into(), does: Does::Touch(json!("hide")) }],
            }])
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, _: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let contacts = self.added_openly(asked.person).await.map_err(|error| error.to_string())?;
            self.show_all(asked, &contacts, Audience::Private).await.map_err(|error| error.to_string())?;
            let said = Some("Only you can see them now".into());
            Ok(Pressed { said, back: serde_json::to_value(Hidden { contacts }).ok() })
        })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async move {
            let Hidden { contacts } = Hidden::deserialize(with).map_err(|error| error.to_string())?;
            self.show_all(asked, &contacts, Audience::Home).await.map_err(|error| error.to_string())
        })
    }
}
