//! Shows single things to other people at home: a list, a trip, or whatever else the AI has made a table for. A thing moves
//! with everything that belongs to it, and the screens over there show it from then on.

use futures::future::BoxFuture;
use hub_home::{Home, Moving, may_move, move_between, why_stays};
use hub_homes::{HomesError, Shareable, Sharer, Thing};
use hub_protocol::{Audience, homes::THINGS};
use uuid::Uuid;

use crate::{Asking, ScreenError, Screens, homes::for_sharer, move_in, moving::told};

struct Found {
    audience: Audience,
    home: Home,
    name: String,
    added_by: Option<Uuid>,
}

/// These are shared in another way, or cannot be. The rest of them would stay behind.
const OTHERS: &[&str] = &[
    "person",
    "organization",
    "calendar",
    "event",
    "folder",
    "file",
    "photo",
    "video",
    "part",
    "album",
    "device",
    "appliance",
    "room",
    "floor",
    "project",
    "paper",
    "post",
];

/// Everything with a row in `entities`.
#[derive(Clone)]
pub struct Things(pub Screens);

impl Things {
    async fn find(&self, asking: Asking, id: Uuid) -> Result<Option<Found>, ScreenError> {
        for (audience, home) in self.0.databases(asking).await? {
            let found = sqlx::query_as(
                "select name, added_by from entities where id = $1 and kind <> all($2) and seen_by = hub.writes()",
            )
            .bind(id)
            .bind(OTHERS)
            .fetch_optional(&mut *home.connection().await?)
            .await?;
            if let Some((name, added_by)) = found {
                return Ok(Some(Found { audience, home, name, added_by }));
            }
        }
        Ok(None)
    }

    async fn move_to(&self, asking: Asking, id: Uuid, audience: Audience) -> Result<(), ScreenError> {
        let Found { audience: now, home, added_by, .. } = self.find(asking, id).await?.ok_or(ScreenError::NotFound)?;
        if now == audience {
            return Ok(());
        }
        may_move(self.0.private.circles(), added_by, asking.person, now, audience).map_err(told)?;
        let databases = self.0.databases(asking).await?;
        let (_, to) = databases.iter().find(|(of, _)| *of == audience).ok_or(ScreenError::NotFound)?;
        let moving = Moving { rows: vec![("entities", "id", id)], ..Moving::default() };
        move_between(&home, to, &moving).await.map_err(told)?;
        // A list needs the page that shows it.
        move_in(to, audience).await
    }
}

impl Shareable for Things {
    fn area(&self) -> &'static str {
        THINGS
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let found = self.find(for_sharer(sharer), id).await?;
            Ok(found.map(|Found { audience, name, .. }| Thing {
                name,
                icon: None,
                ways: vec![],
                audience,
                can_move: true,
                state: String::new(),
                shows: vec![],
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let found = self.find(for_sharer(sharer), id).await?;
            Ok(found.and_then(|found| why_stays(found.added_by, sharer.person)).map(str::to_owned))
        })
    }

    fn show_to<'a>(
        &'a self,
        sharer: Sharer,
        item: &'a str,
        audience: Audience,
    ) -> BoxFuture<'a, hub_homes::Result<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            self.move_to(for_sharer(sharer), id, audience).await.map_err(HomesError::from)
        })
    }
}
