//! Trying an add-on out before anybody has it, in a copy of the database it would go into.
//!
//! Only the person who tries it sees the copy, and only through the page. It is there until they are done with it.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use hub_home::{Asking, Home, PrivateHome};
use hub_protocol::{
    Audience,
    add_ons::{Package, Trial},
};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{AssertSqlSafe, FromRow, types::Json};
use uuid::Uuid;

use crate::{
    AddOns, AddOnsError, Received, Result, Target,
    install::{self, Site, There, install},
};

/// Nobody comes back to one after that, and each of them is as large as everything that is in the database.
const FORGOTTEN: &str = "7 days";
const NOW_AND_THEN: Duration = Duration::from_secs(60 * 60);

/// The copies, by who tries something out and the page there.
#[derive(Default)]
pub struct Trials(Mutex<HashMap<(Uuid, Uuid), (Audience, Home)>>);

impl Trials {
    fn put(&self, user: Uuid, screen: Uuid, copy: (Audience, Home)) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert((user, screen), copy);
    }

    fn take(&self, user: Uuid, screen: Uuid) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(&(user, screen));
    }
}

impl hub_screens::Trials for Trials {
    fn copy(&self, asking: Asking, screen: Uuid) -> Option<(Audience, Home)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(&(asking.user, screen)).cloned()
    }
}

#[derive(FromRow)]
struct TrialRow {
    id: Uuid,
    user_id: Uuid,
    owner: Option<Uuid>,
    audience: Json<Audience>,
    guest: Uuid,
    /// None while the copy is being made.
    screen: Option<Uuid>,
    since: SqlTimestamp,
}

impl TrialRow {
    fn shown(&self) -> Option<Trial> {
        Some(Trial { screen: self.screen?, audience: self.audience.0, since: self.since.to_jiff() })
    }
}

const ROWS: &str = "select id, user_id, owner, audience, guest, screen, since from trials";

impl AddOns {
    async fn trials(&self, which: &'static str, id: Uuid) -> Result<Vec<TrialRow>> {
        let query = AssertSqlSafe(format!("{ROWS} where {which} = $1"));
        Ok(sqlx::query_as(query).bind(id).fetch_all(self.pool()).await?)
    }

    pub(crate) async fn trial_of(&self, me: Asking, received: Uuid) -> Result<Option<Trial>> {
        let all = self.trials("received", received).await?;
        Ok(all.iter().find(|one| one.user_id == me.user).and_then(TrialRow::shown))
    }

    /// Lets this person try it with a copy of what these people have. One that they are trying already goes on.
    pub async fn try_out(&self, me: Asking, id: Uuid, audience: Audience) -> Result<Trial> {
        let received = self.find(id).await?;
        let package = install::read(&received.package).map_err(AddOnsError::Refused)?;
        for trial in self.trials("received", id).await?.into_iter().filter(|one| one.user_id == me.user) {
            match trial.shown() {
                Some(shown) if shown.audience == audience => return Ok(shown),
                Some(_) => self.end(&trial).await?,
                None => return Err(AddOnsError::Refused("The copy for this is still being made".into())),
            }
        }
        let Target { owner, place } = self.target(me, audience).await?;
        let there = self.there(me, &received, audience).await?;
        // Written down first, so that the copy is found again if the hub stops while it is being made.
        let trial: TrialRow = sqlx::query_as(
            "insert into trials (id, received, user_id, owner, audience) values ($1, $2, $3, $4, $5)
             returning id, user_id, owner, audience, guest, screen, since",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(me.user)
        .bind(owner)
        .bind(Json(audience))
        .fetch_one(self.pool())
        .await?;
        let begun = self.begin(me, &received, &package, &place, &trial, there).await;
        if begun.is_err()
            && let Err(error) = self.end(&trial).await
        {
            tracing::warn!("A copy for trying something out stays behind: {error}");
        }
        begun
    }

    async fn begin(
        &self,
        me: Asking,
        received: &Received,
        package: &Package,
        place: &PrivateHome,
        trial: &TrialRow,
        there: Option<There>,
    ) -> Result<Trial> {
        place.restore_points.begin_to_try(trial.id).await?;
        let copy = place.restore_points.trial(&place.home, trial.id);
        let there = match there {
            // The real page keeps its address, so the one here gets another.
            Some(There { guest, screen: real }) => {
                let screen = Uuid::now_v7();
                let move_it = "update screens set screen = $2 where screen = $1";
                sqlx::query(move_it).bind(real).bind(screen).execute(&mut *copy.connection().await?).await?;
                Some(There { guest, screen })
            }
            None => None,
        };
        let setup = &self.0.setup;
        let site = Site { audience: trial.audience.0, own: &copy, family: &setup.home, libraries: &setup.libraries };
        let installed = install(&site, package, &received.home_name, there, &self.viewer(me).await?, me).await?;
        let row: TrialRow = sqlx::query_as(
            "update trials set guest = $2, screen = $3, since = now() where id = $1
             returning id, user_id, owner, audience, guest, screen, since",
        )
        .bind(trial.id)
        .bind(installed.there.guest)
        .bind(installed.there.screen)
        .fetch_one(self.pool())
        .await?;
        self.0.trials.put(me.user, installed.there.screen, (trial.audience.0, copy));
        self.tell();
        row.shown().ok_or(AddOnsError::NotFound)
    }

    /// This person is done with it. The add-on itself stays, for others and for later.
    pub async fn end_trial(&self, me: Asking, received: Uuid) -> Result<()> {
        for trial in self.trials("received", received).await?.into_iter().filter(|one| one.user_id == me.user) {
            self.end(&trial).await?;
        }
        self.tell();
        Ok(())
    }

    pub(crate) async fn end_trials_of(&self, received: Uuid) -> Result<()> {
        for trial in self.trials("received", received).await? {
            self.end(&trial).await?;
        }
        Ok(())
    }

    async fn end(&self, trial: &TrialRow) -> Result<()> {
        let setup = &self.0.setup;
        if let Some(screen) = trial.screen {
            self.0.trials.take(trial.user_id, screen);
        }
        let points = match trial.owner {
            None => Some(setup.restore_points.clone()),
            // The copies of somebody who is gone are gone with them.
            Some(owner) => setup.private.open_if_there(owner).await?.map(|place| place.restore_points),
        };
        if let Some(points) = points {
            points.end_trial(trial.id).await?;
        }
        let is_real = "select exists (select from added where guest = $1)";
        if !sqlx::query_scalar::<_, bool>(is_real).bind(trial.guest).fetch_one(self.pool()).await? {
            setup.home.show_out(trial.guest).await?;
        }
        sqlx::query("delete from trials where id = $1").bind(trial.id).execute(self.pool()).await?;
        Ok(())
    }

    /// Finds the trials again that people have begun before this hub started, and removes what is left of those that were
    /// only half made then.
    pub(crate) async fn go_on_with_trials(&self) -> Result<()> {
        let setup = &self.0.setup;
        let rows: Vec<TrialRow> = sqlx::query_as(ROWS).fetch_all(self.pool()).await?;
        for row in &rows {
            let Some(screen) = row.screen else {
                self.end(row).await?;
                continue;
            };
            let place = match row.owner {
                None => Some((setup.home.clone(), setup.restore_points.clone())),
                Some(owner) => {
                    setup.private.open_if_there(owner).await?.map(|place| (place.home, place.restore_points))
                }
            };
            if let Some((home, points)) = place {
                self.0.trials.put(row.user_id, screen, (row.audience.0, points.trial(&home, row.id)));
            }
        }
        Ok(())
    }

    pub(crate) async fn keep_trials(&self) {
        loop {
            let old = AssertSqlSafe(format!("{ROWS} where since < now() - interval '{FORGOTTEN}'"));
            let done = async {
                let old: Vec<TrialRow> = sqlx::query_as(old).fetch_all(self.pool()).await?;
                for trial in &old {
                    self.end(trial).await?;
                }
                if !old.is_empty() {
                    self.tell();
                }
                Ok::<_, AddOnsError>(())
            };
            if let Err(error) = done.await {
                tracing::warn!("Old copies for trying something out could not be removed: {error}");
            }
            tokio::time::sleep(NOW_AND_THEN).await;
        }
    }
}
