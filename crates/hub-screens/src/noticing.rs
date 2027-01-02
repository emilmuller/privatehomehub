//! What screens notice. A screen that defines `notices()`, such as the chores, points something out to somebody in the
//! overview of their day, and its buttons run the actions of the screen.

use futures::future::try_join_all;
use hub_homes::{Outsider, Shared};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Audience,
    homes::SCREENS,
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
    screens::{Act, Doing, Noticed},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{Asking, Ran, Row, ScreenError, Screens, Task, heal, list, on_calendar::emoji, side_by_side};

/// More than this from one screen is a list, and that is what the screen is for.
const MOST: usize = 4;

/// What a button does, and what takes it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Deed {
    screen: Uuid,
    doing: Doing,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    back: Option<Doing>,
}

/// What is in the presses of a notice.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Pressing {
    Deed(Deed),
    /// Agrees that this home sees everything that a page shows by now.
    Share {
        share: Uuid,
        with: Uuid,
    },
}

impl Screens {
    /// Pages that this person has shared and that show more by now. The other homes wait until they have agreed.
    async fn outgrown(&self, asked: &Asked) -> Result<Vec<Notice>, ScreenError> {
        let shared = self.shared().await?.into_iter();
        let waiting =
            shared.filter(|(shared, _, shows, _)| shared.given.by.account == asked.user && !shared.given.knows(shows));
        let notice = |(shared, row, _, audience): (Shared, Row, Vec<String>, Audience)| {
            let pressing = Pressing::Share { share: row.screen, with: shared.home.id };
            Notice {
                id: format!("{}:shared:{}", row.screen, shared.home.id),
                kind: "shared".into(),
                icon: emoji(&row.icon).map_or("🏠", |emoji| emoji.as_str()).into(),
                title: format!("{} now shows more", row.name),
                text: format!("{} can't see it until you share the new version.", shared.home.name),
                weight: Weight::default(),
                at: None,
                people: vec![],
                private: audience != Audience::Home,
                about: None,
                opens: Some(Thing::new(ThingKind::Screen, row.screen)),
                presses: serde_json::to_value(pressing)
                    .map(|with| vec![Press { label: "Share new version".into(), does: Does::Touch(with) }])
                    .unwrap_or_default(),
            }
        };
        Ok(waiting.map(notice).collect())
    }

    async fn noticed(&self, asked: &Asked) -> Result<Vec<Notice>, ScreenError> {
        let asking = Asking { user: asked.user, person: asked.person };
        let databases = self.databases(asking).await?;
        let viewer = self.viewer(asking, asked.zone.iana_name()).await?;
        let people = self.family.people().await?;
        let person = |name: &str| people.iter().find(|person| person.name == name).map(|person| person.id);
        let mut found = self.outgrown(asked).await?;
        let troubles =
            databases.iter().map(|(audience, home)| heal::troubles(home, asked, *audience != Audience::Home));
        let (troubles, lists) =
            futures::try_join!(try_join_all(troubles), try_join_all(databases.iter().map(|(_, home)| list(home))))?;
        for (((audience, home), troubles), rows) in databases.iter().zip(troubles).zip(lists) {
            let (reach, private) = (self.reach_of(*audience, home), *audience != Audience::Home);
            found.extend(troubles);
            let rows = rows.into_iter().filter(|row| row.brings().notices);
            let ran = side_by_side(rows.map(async |row| {
                let ran = heal::show(reach, &row, &viewer, &Map::new(), || Task::Notices).await;
                (row, ran)
            }));
            for (row, ran) in ran.await {
                match ran {
                    Ok(Ran { noticed, .. }) => found.extend(noticed.into_iter().take(MOST).map(|noticed| {
                        let people = noticed.person.as_deref().and_then(person).into_iter().collect();
                        Notice { people, private, ..notice(&row, noticed, asked) }
                    })),
                    // Then nobody knows what is the matter, which is not the same as nothing.
                    Err(error @ (ScreenError::Home(_) | ScreenError::Database(_))) => return Err(error),
                    // The rest of the day has nothing to do with it.
                    Err(error) => tracing::warn!("The screen {} cannot say what it noticed: {error}", row.id),
                }
            }
        }
        Ok(found)
    }
}

fn notice(row: &Row, noticed: Noticed, asked: &Asked) -> Notice {
    let deed = |act: Option<Act>| match act {
        Some(Act::Run { action, with, confirm: None, of, shares: None, at: None }) => {
            Some(Doing { action, with, values: Map::new(), of, at: None })
        }
        _ => None,
    };
    let presses = noticed.buttons.into_iter().filter_map(|button| {
        let does = match button.press {
            Act::Ask(text) => Does::Ask(text),
            press => {
                let deed = Deed { screen: row.screen, doing: deed(Some(press))?, back: deed(button.undo) };
                Does::Touch(serde_json::to_value(deed).ok()?)
            }
        };
        Some(Press { label: button.label, does })
    });
    let at = noticed.day.map(|day| match noticed.time {
        Some(time) => asked.zone.to_timestamp(day.to_datetime(time)).unwrap_or(asked.now),
        None => hub_dates::day_start(day, &asked.zone),
    });
    let opens = match noticed.press {
        Some(Act::Open(thing)) => thing,
        _ => Thing::new(ThingKind::Screen, row.screen),
    };
    let icon = noticed.icon.as_deref().and_then(emoji).or_else(|| emoji(&row.icon));
    Notice {
        id: format!("{}:{}", row.screen, noticed.id),
        kind: format!("{}:{}", row.screen, noticed.kind.unwrap_or_default()),
        icon: icon.map_or("📋", |emoji| emoji.as_str()).into(),
        title: noticed.title,
        text: noticed.text.unwrap_or_default(),
        // Nobody can turn off danger, so what the AI wrote does not decide what that is.
        weight: noticed.weight.min(Weight::Urgent),
        at,
        people: vec![],
        private: false,
        about: None,
        opens: Some(opens),
        presses: presses.collect(),
    }
}

impl Lookout for Screens {
    fn id(&self) -> &'static str {
        "screen"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.noticed(asked).await.map_err(|error| error.to_string()) })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let deed = match serde_json::from_value(with.clone()).map_err(|error| error.to_string())? {
                Pressing::Deed(deed) => deed,
                Pressing::Share { share, with } => {
                    let item = share.to_string();
                    let given = self
                        .homes
                        .given(Outsider::Home(with), SCREENS, &item)
                        .await
                        .map_err(|error| error.to_string())?;
                    let access = given.ok_or("This isn't shared anymore")?.access;
                    let shared = self.homes.share_thing(asked.user, with, SCREENS, &item, access).await;
                    shared.map_err(|error| error.to_string())?;
                    return Ok(Pressed::default());
                }
            };
            let zone = asked.zone.iana_name();
            self.act((asked.user, asked.person), deed.screen, deed.doing, zone)
                .await
                .map_err(|error| error.to_string())?;
            let back = deed.back.map(|doing| Deed { screen: deed.screen, doing, back: None });
            Ok(Pressed { said: None, back: back.and_then(|back| serde_json::to_value(back).ok()) })
        })
    }

    /// Like touching the screen, so nobody can do more this way than they could there.
    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async {
            let deed: Deed = serde_json::from_value(with.clone()).map_err(|_| "This can't be undone".to_owned())?;
            let zone = asked.zone.iana_name();
            let done = self.act((asked.user, asked.person), deed.screen, deed.doing, zone).await;
            done.map(drop).map_err(|error| error.to_string())
        })
    }
}
