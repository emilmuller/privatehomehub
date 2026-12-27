use std::sync::Arc;

use futures::future::{BoxFuture, try_join_all};
use hub_live::{Live, To};
use hub_postgres::{AccountDatabase, AccountDatabases, PerAccount};
use hub_protocol::Audience;
use uuid::Uuid;

use crate::{Circles, Doer, Home, HomeError, Preview, RestorePoints, Result, Someone};

/// The database of one person, or of a circle, which nobody else's AI can connect to.
///
/// It starts out with the same tables as the shared one and can be reshaped and rolled back just like it.
#[derive(Clone)]
pub struct PrivateHome {
    pub home: Home,
    pub restore_points: RestorePoints,
}

/// Who wants to see something: the account, and the person it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asking {
    pub user: Uuid,
    pub person: Uuid,
}

/// Puts the tables of a feature into a private database. It happens before anybody else gets to use the database, so that
/// the AI finds the calendar there instead of inventing one of its own. It says whether the database is private to one
/// person or belongs to a circle.
pub type Furnish = Arc<dyn Fn(Home, Audience) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

/// Opens the private database of an account or a circle, creating it on first use. Cheap to clone.
///
/// Whoever holds this can reach the private data of everyone, so only ever pass on the [`PrivateHome`] of the account a
/// piece of work is for.
#[derive(Clone)]
pub struct PrivateHomes {
    databases: PerAccount<PrivateHome>,
    furnish: Arc<[Furnish]>,
    live: Live,
    circles: Circles,
}

impl PrivateHomes {
    pub fn new(databases: &AccountDatabases, furnish: Vec<Furnish>, live: Live, circles: Circles) -> Self {
        Self { databases: databases.each("private"), furnish: furnish.into(), live, circles }
    }

    pub fn circles(&self) -> &Circles {
        &self.circles
    }

    /// Whose private database is meant when this person says it: the id of their account or of a circle that they are in.
    /// `None` if it is the family's, which is no private one.
    pub fn owner(&self, audience: Audience, user: Uuid, person: Uuid) -> Result<Option<Uuid>> {
        match audience {
            Audience::Home => Ok(None),
            Audience::Private => Ok(Some(user)),
            Audience::Circle(id) if self.circles.for_person(id, person).is_some() => Ok(Some(id)),
            // Whoever is not in it does not hear that it exists.
            Audience::Circle(_) => Err(HomeError::NoSuchCircle),
        }
    }

    /// All private databases that this person may see, their own first.
    pub async fn reach(&self, user: Uuid, person: Uuid) -> Result<Vec<(Audience, PrivateHome)>> {
        let circles = self.circles.of(person).into_iter().map(|circle| (Audience::Circle(circle.id), circle.id));
        let all = std::iter::once((Audience::Private, user)).chain(circles);
        try_join_all(all.map(async |(audience, owner)| Ok((audience, self.open(owner).await?)))).await
    }

    /// Every database that this person may see, beginning with the one that the fewest people see: their own, those of
    /// their circles, and that of the family.
    ///
    /// Whoever looks for something by its id goes through them in this order, because the same id can be in two of them:
    /// a restore point brings back what has moved since, and somebody can make up an id. This way, a change goes to where
    /// fewer people see it, and nobody learns anything by putting something with the same id where everyone sees it.
    pub async fn everywhere(&self, family: &Home, user: Uuid, person: Uuid) -> Result<Vec<(Audience, Home)>> {
        let own = self.reach(user, person).await?.into_iter().map(|(audience, own)| (audience, own.home));
        Ok(own.chain([(Audience::Home, family.clone())]).collect())
    }

    /// `user` is the id of the account, not of the person it belongs to, or that of a circle.
    pub async fn open(&self, user: Uuid) -> Result<PrivateHome> {
        self.databases.open(user, async |database| self.make(user, database).await).await
    }

    /// The same for whoever only wants to look: `None` if this account has never used its database.
    pub async fn open_if_there(&self, user: Uuid) -> Result<Option<PrivateHome>> {
        self.databases.open_if_there(user, async |database| self.make(user, database).await).await
    }

    /// It is the hub that does this, and it is real, whatever the one who needs it first is doing.
    async fn make(&self, user: Uuid, database: &AccountDatabase<'_>) -> Result<PrivateHome> {
        Doer::nobody(Preview::none(self.prepare(user, database))).await
    }

    async fn prepare(&self, user: Uuid, database: &AccountDatabase<'_>) -> Result<PrivateHome> {
        let (its, admin) = database.with_admin();
        let audience = if self.circles.is_known(user) { Audience::Circle(user) } else { Audience::Private };
        let furnish = self.furnish.clone();
        let restore_points =
            RestorePoints::new(admin.clone(), its, &self.live, To::User(user)).with_update(move |home| {
                let furnish = furnish.clone();
                Box::pin(async move {
                    for furnish in furnish.iter() {
                        // The feature tries again when somebody uses it. Until then the rest of the database is still good.
                        if let Err(error) = furnish(home.clone(), audience).await {
                            tracing::error!("A private database is missing the tables of a feature: {error:#}");
                        }
                    }
                    Ok(())
                })
            });
        restore_points.clean_up().await?;
        let home = restore_points.open(database.pool()).await?;
        Ok(PrivateHome { home, restore_points })
    }

    /// Only if somebody has used it since the hub started. Otherwise it cannot have changed.
    pub fn if_open(&self, user: Uuid) -> Option<PrivateHome> {
        self.databases.if_open(user)
    }

    /// Whether this account has ever used its database.
    pub async fn is_there(&self, user: Uuid) -> Result<bool> {
        Ok(self.databases.is_there(user).await?)
    }

    /// Deletes the database of an account and its restore points. This cannot be undone.
    pub async fn remove(&self, user: Uuid) -> Result<()> {
        Ok(self.databases.remove(user).await?)
    }

    /// Somebody has another name, or has moved in or out. Whoever stands in for them in one of these databases follows. A
    /// database that nobody has used since the hub started learns of it when it is opened.
    pub async fn follow(&self, all: &[Someone]) -> Result<()> {
        for own in self.opened() {
            // The hub does this, and not whoever has changed them.
            Doer::nobody(own.home.follow(all)).await?;
        }
        Ok(())
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<PrivateHome> {
        self.databases.opened()
    }
}
