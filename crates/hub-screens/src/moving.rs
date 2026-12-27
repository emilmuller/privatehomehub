//! Shows a page to other people at home. It moves into their database, with all of its versions and everything that was
//! made for it.

use hub_home::{HomeError, Moving, may_move, move_between, own_tables, why_stays};
use hub_protocol::Audience;
use serde_json::Map;
use uuid::Uuid;

use crate::{Asking, Kept, ScreenError, Screens, Task, list, run::run};

/// Where a page comes from.
pub(crate) struct Origin {
    /// Every home has it, so there is nothing to show to anybody.
    is_included: bool,
    /// Whoever wanted it first. Nobody if the hub did.
    made_by: Option<Uuid>,
}

pub(crate) async fn origin(kept: &Kept) -> Result<Origin, ScreenError> {
    let query =
        "select coalesce(bool_or(from_hub), false), (array_agg(made_by order by id))[1] from screens where screen = $1";
    let (is_included, made_by) =
        sqlx::query_as(query).bind(kept.row.screen).fetch_one(&mut *kept.home.connection().await?).await?;
    Ok(Origin { is_included, made_by })
}

fn refuse<T>(why: impl Into<String>) -> Result<T, ScreenError> {
    Err(ScreenError::Refused(why.into()))
}

/// Why something has to stay is for people to read.
pub(crate) fn told(error: HomeError) -> ScreenError {
    match error {
        HomeError::Stays(why) => ScreenError::Refused(why),
        other => other.into(),
    }
}

/// Why nobody can choose who sees a page.
pub(crate) fn fixed(origin: &Origin) -> Option<&'static str> {
    origin.is_included.then_some("This page is included for everyone at home, so you can't change who sees it")
}

impl Screens {
    /// Why whoever asks can't hide a page from anyone who sees it.
    pub(crate) async fn why_stays(&self, asking: Asking, id: Uuid) -> Result<Option<&'static str>, ScreenError> {
        let kept = self.find(asking, id).await?;
        let origin = origin(&kept).await?;
        Ok(fixed(&origin).or_else(|| why_stays(origin.made_by, asking.person)))
    }

    pub(crate) async fn move_to(&self, asking: Asking, id: Uuid, audience: Audience) -> Result<(), ScreenError> {
        let kept = self.find(asking, id).await?;
        if kept.audience == audience {
            return Ok(());
        }
        let Kept { home, row, .. } = &kept;
        let databases = self.databases(asking).await?;
        let (_, to) = databases.iter().find(|(of, _)| *of == audience).ok_or(ScreenError::NotFound)?;
        let origin = origin(&kept).await?;
        if let Some(why) = fixed(&origin) {
            return refuse(why);
        }
        may_move(self.private.circles(), origin.made_by, asking.person, kept.audience, audience).map_err(told)?;
        if row.brings().replaces.is_some() {
            return refuse("This replaces a page of the app. Ask the assistant to change who sees it");
        }
        if list(to).await?.iter().any(|other| other.name.to_lowercase() == row.name.to_lowercase()) {
            return refuse(format!("They already have a page called “{}”", row.name));
        }
        let tables = own_tables(home, &row.code).await.map_err(told)?;
        for other in list(home).await?.into_iter().filter(|other| other.screen != id) {
            if !own_tables(home, &other.code).await.map_err(told)?.is_disjoint(&tables) {
                return refuse(format!("“{}” uses the same data. Ask the assistant to change both", other.name));
            }
        }
        let moving = Moving { tables, rows: vec![("screens", "screen", id)], code: &row.code, ..Moving::default() };
        move_between(home, to, &self.family, &moving).await.map_err(told)?;

        // It can have read something that isn't there.
        if row.broken.is_none() {
            let viewer = self.viewer(asking, None).await?;
            let ran = run(self.reach_of(audience, to), &row.code, &viewer, Map::new(), Task::Look).await;
            if let Err(ScreenError::Broken(problem)) = ran {
                tracing::info!("“{}” doesn't work for others: {problem}", row.name);
                move_between(to, home, &self.family, &moving).await.map_err(told)?;
                return refuse("This page only works with your own data. Ask the assistant to change it");
            }
        }
        Ok(())
    }
}
