use std::{collections::HashMap, sync::Arc, time::Duration};

use futures::future::{BoxFuture, try_join_all};
use hub_live::Live;
use hub_postgres::Places;
use hub_protocol::Audience;
use parking_lot::Mutex;
use uuid::Uuid;

use crate::{Circles, Doer, Home, HomeError, Preview, RestorePoints, Result, rooms::Rooms};

/// How often it looks for copies that nobody uses.
const TIDY: Duration = Duration::from_secs(5 * 60);

/// What only one person sees, or a circle. Nobody else's AI can get to it.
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

/// Gives somebody what they begin with in a feature, such as their first calendar. It happens before anybody gets to use it.
/// It says whether it is private to one person or belongs to a circle.
pub type Furnish = Arc<dyn Fn(Home, Audience) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

/// Opens what is private to an account or a circle. Cheap to clone.
///
/// Whoever holds this can reach the private data of everyone, so only ever pass on the [`PrivateHome`] of the account a
/// piece of work is for.
#[derive(Clone)]
pub struct PrivateHomes {
    rooms: Rooms,
    furnish: Arc<[Furnish]>,
    live: Live,
    circles: Circles,
    places: Places<PrivateHome>,
    /// The circles that somebody was in when they were last here.
    known: Arc<Mutex<HashMap<Uuid, Vec<Uuid>>>>,
}

impl PrivateHomes {
    pub fn new(rooms: &Rooms, furnish: Vec<Furnish>, live: Live, circles: Circles) -> Self {
        Self {
            rooms: rooms.clone(),
            furnish: furnish.into(),
            live,
            circles,
            places: Places::default(),
            known: Arc::default(),
        }
    }

    pub fn circles(&self) -> &Circles {
        &self.circles
    }

    /// Whose private things are meant when this person says it: the id of their account or of a circle that they are in.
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

    /// Everything private that this person may see, their own first.
    pub async fn reach(&self, user: Uuid, person: Uuid) -> Result<Vec<(Audience, PrivateHome)>> {
        let circles: Vec<Uuid> = self.circles.of(person).into_iter().map(|circle| circle.id).collect();
        self.knows(user, &circles).await?;
        let circles = circles.into_iter().map(|circle| (Audience::Circle(circle), circle));
        let all = std::iter::once((Audience::Private, user)).chain(circles);
        try_join_all(all.map(async |(audience, owner)| Ok((audience, self.open(owner).await?)))).await
    }

    /// Somebody can note something in private about what a circle has, for as long as they are in it.
    async fn knows(&self, user: Uuid, circles: &[Uuid]) -> Result<()> {
        if self.known.lock().get(&user).is_some_and(|known| known == circles) {
            return Ok(());
        }
        self.open(user).await?;
        // This is real as well, also while somebody looks at a preview.
        Preview::none(self.rooms.set_known(user, circles)).await?;
        self.known.lock().insert(user, circles.to_vec());
        Ok(())
    }

    /// Everything that this person may see, beginning with what the fewest people see: their own, that of their circles, and
    /// that of the family.
    ///
    /// Whoever looks for something by its id goes through them in this order, because several of them can have noted something
    /// about the same thing. This way, a change goes to where fewer people see it.
    pub async fn everywhere(&self, family: &Home, user: Uuid, person: Uuid) -> Result<Vec<(Audience, Home)>> {
        let own = self.reach(user, person).await?.into_iter().map(|(audience, own)| (audience, own.home));
        Ok(own.chain([(Audience::Home, family.clone())]).collect())
    }

    /// Lets go of the copies for programs that nobody uses any more. Runs until it is stopped.
    pub async fn keep_tidy(self) {
        let mut often = tokio::time::interval(TIDY);
        loop {
            often.tick().await;
            if let Err(error) = self.rooms.tidy().await {
                tracing::warn!("Copies that nobody uses are still there: {error}");
            }
        }
    }

    /// `user` is the id of the account, not of the person it belongs to, or that of a circle.
    pub async fn open(&self, user: Uuid) -> Result<PrivateHome> {
        self.places.open(user, async || self.prepare(user).await).await
    }

    /// The same for whoever only wants to look: `None` if this account has never had anything private.
    pub async fn open_if_there(&self, user: Uuid) -> Result<Option<PrivateHome>> {
        self.places.open_if(user, async || self.rooms.is_known(user).await, async || self.prepare(user).await).await
    }

    /// It is the hub that does this, and it is real, whatever the one who needs it first is doing.
    async fn prepare(&self, user: Uuid) -> Result<PrivateHome> {
        Doer::nobody(Preview::none(self.furnished(user))).await
    }

    async fn furnished(&self, user: Uuid) -> Result<PrivateHome> {
        let home = self.rooms.seen_by(user).await?;
        let audience = if self.circles.is_known(user) { Audience::Circle(user) } else { Audience::Private };
        for furnish in self.furnish.iter() {
            // The feature tries again when the hub starts. Until then the rest is still good.
            if let Err(error) = furnish(home.clone(), audience).await {
                tracing::error!("Somebody does not have what everyone begins with: {error:#}");
            }
        }
        Ok(PrivateHome { restore_points: RestorePoints::new(&home, &self.live), home })
    }

    /// Only if somebody has used it since the hub started. Otherwise it cannot have changed.
    pub fn if_open(&self, user: Uuid) -> Option<PrivateHome> {
        self.places.if_open(user)
    }

    /// Whether this account has ever had anything private.
    pub async fn is_there(&self, user: Uuid) -> Result<bool> {
        self.places.is_there(user, async || self.rooms.is_known(user).await).await
    }

    /// Deletes everything that only this account sees. This cannot be undone.
    pub async fn remove(&self, user: Uuid) -> Result<()> {
        let erase = async || {
            self.known.lock().remove(&user);
            self.rooms.remove(user).await
        };
        self.places.remove(user, erase).await
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<PrivateHome> {
        self.places.opened()
    }
}
