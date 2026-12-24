//! What the hub noticed for somebody: that nobody is free to fetch a child, that a letter waits, that a chore is late.
//!
//! Every part of the hub can notice something. It implements [`Lookout`], and says what is the matter for one person at
//! the moment they look. Nothing is kept and no model is asked, so looking is cheap and never out of date. [`Notices`]
//! puts what they all found in one order, leaves out what the person has waved off, and learns from it.

mod asked;
mod order;
mod routes;
mod store;

use std::{
    pin::Pin,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use futures::future::join_all;
use hub_home::{Home, HomeError, PrivateHomes};
use hub_live::{Live, To};
use hub_protocol::notices::{Does, NOTICES, Notice, NoticeKind, PressNotice, Pressed, TakeBack, WantNotices};
use serde_json::Value;
use uuid::Uuid;

pub use asked::{Asked, Here};
pub use routes::router;
use store::Store;

/// Longer than this, nobody waits for one of the parts.
const PATIENCE: Duration = Duration::from_secs(5);

/// An error is a sentence for people.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// A part of the hub that notices things.
pub trait Lookout: Send + Sync + 'static {
    /// Never changes, because people's choices remember it. Such as `letters`.
    fn id(&self) -> &'static str;

    /// Everything that is the matter for one person now. It may only use what they can see themselves. It is asked again
    /// at every change, so it should be quick, and it never asks a model.
    ///
    /// [`Notice::id`] and [`Notice::kind`] are names of its own. The name of the part is put in front of them later.
    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>>;

    /// Somebody pressed one of the buttons. It is always one that is on the notice at this moment.
    fn press<'a>(&'a self, _: &'a Asked, _: &'a Notice, _with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async { Err("This cannot be done here".into()) })
    }

    /// Takes back what a press did. `with` is [`Pressed::back`], but it has been on a computer of theirs, so anything can
    /// be in it.
    fn take_back<'a>(&'a self, _: &'a Asked, _with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async { Err("This cannot be taken back here".into()) })
    }

    /// Says what somebody did with a notice, for a part that learns from it.
    fn reacted<'a>(&'a self, _: &'a Asked, _: &'a Notice, _: Reaction) -> Answer<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reaction {
    WavedOff,
    /// They changed their mind about waving it off.
    BroughtBack,
    /// They used one of its buttons, so it was worth pointing out.
    Pressed,
}

#[derive(Debug, thiserror::Error)]
pub enum NoticeError {
    /// It has been settled, or somebody else was faster.
    #[error("this is no longer the matter")]
    Gone,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = NoticeError> = std::result::Result<T, E>;

/// Everything that the hub notices. Cheap to clone.
#[derive(Clone)]
pub struct Notices {
    lookouts: Arc<RwLock<Vec<Arc<dyn Lookout>>>>,
    private: PrivateHomes,
    live: Live,
}

/// Puts the tables of this feature into a private database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: Home) -> Result<()> {
    Store::open(home).await.map(drop)
}

impl Notices {
    /// Begins with nobody on the lookout, because the parts that notice something may need this first.
    pub fn new(private: PrivateHomes, live: Live) -> Self {
        Self { lookouts: Arc::default(), private, live }
    }

    pub fn add(&self, lookout: impl Lookout) {
        self.lookouts.write().unwrap_or_else(PoisonError::into_inner).push(Arc::new(lookout));
    }

    fn lookouts(&self) -> Vec<Arc<dyn Lookout>> {
        self.lookouts.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Tells the apps to look again, for what is not in a table that speaks for itself.
    pub fn changed(&self, to: To) {
        self.live.tell(to, NOTICES);
    }

    /// What is the matter for somebody now, the most important first. For the few that belong in front, see
    /// [`in_front`](hub_protocol::notices::in_front).
    pub async fn of(&self, asked: &Asked) -> Result<Vec<Notice>> {
        let lookouts = self.lookouts();
        let (found, store) =
            futures::join!(join_all(lookouts.iter().map(|lookout| look(&**lookout, asked))), self.store(asked.user));
        let known = store?.known().await?;
        Ok(order::arrange(found.into_iter().flatten().collect(), &known, asked.now))
    }

    pub async fn press(&self, asked: &Asked, press: &PressNotice) -> Result<Pressed> {
        let (lookout, notice) = self.find(asked, &press.id).await?.ok_or(NoticeError::Gone)?;
        let pressed = match &press.with {
            Some(with) => {
                let offers = |does: &Does| matches!(does, Does::Touch(offered) if offered == with);
                if !notice.presses.iter().any(|press| offers(&press.does)) {
                    return Err(NoticeError::Gone);
                }
                in_time(lookout.press(asked, &own(&*lookout, &notice), with)).await.map_err(NoticeError::Invalid)?
            }
            None => Pressed::default(),
        };
        self.store(asked.user).await?.pressed(&notice).await?;
        tell(&*lookout, asked, &notice, Reaction::Pressed).await;
        self.changed(To::User(asked.user));
        Ok(pressed)
    }

    pub async fn take_back(&self, asked: &Asked, back: &TakeBack) -> Result<()> {
        let lookout = self.lookout_of(&back.id).ok_or(NoticeError::Gone)?;
        in_time(lookout.take_back(asked, &back.with)).await.map_err(NoticeError::Invalid)?;
        self.changed(To::User(asked.user));
        Ok(())
    }

    /// Leaves one out from now on. When it is no longer there anyway, nothing happens.
    pub async fn wave_off(&self, asked: &Asked, id: &str) -> Result<()> {
        let Some((lookout, notice)) = self.find(asked, id).await? else { return Ok(()) };
        self.store(asked.user).await?.wave_off(&notice).await?;
        tell(&*lookout, asked, &notice, Reaction::WavedOff).await;
        Ok(())
    }

    pub async fn bring_back(&self, asked: &Asked, id: &str) -> Result<()> {
        self.store(asked.user).await?.bring_back(id).await?;
        if let Some((lookout, notice)) = self.find(asked, id).await? {
            tell(&*lookout, asked, &notice, Reaction::BroughtBack).await;
        }
        Ok(())
    }

    /// The sorts of notices that somebody has had an opinion about.
    pub async fn kinds(&self, user: Uuid) -> Result<Vec<NoticeKind>> {
        self.store(user).await?.kinds().await
    }

    pub async fn want(&self, user: Uuid, want: &WantNotices) -> Result<()> {
        self.store(user).await?.want(want).await?;
        self.changed(To::User(user));
        Ok(())
    }

    async fn store(&self, user: Uuid) -> Result<Store> {
        Store::open(self.private.open(user).await?.home).await
    }

    fn lookout_of(&self, id: &str) -> Option<Arc<dyn Lookout>> {
        let (part, _) = id.split_once(':')?;
        self.lookouts().into_iter().find(|lookout| lookout.id() == part)
    }

    /// Asks its part whether it is still the matter, so that nobody can press what is not offered to them.
    async fn find(&self, asked: &Asked, id: &str) -> Result<Option<(Arc<dyn Lookout>, Notice)>> {
        let Some(lookout) = self.lookout_of(id) else { return Ok(None) };
        let notice = look(&*lookout, asked).await.into_iter().find(|notice| notice.id == id);
        Ok(notice.map(|notice| (lookout, notice)))
    }
}

/// What one part found, with its name in front of the ids. A part that has trouble must not cost people the rest.
async fn look(lookout: &dyn Lookout, asked: &Asked) -> Vec<Notice> {
    let part = lookout.id();
    let mut notices = in_time(lookout.look(asked)).await.unwrap_or_else(|error| {
        tracing::warn!("{part} cannot say what is the matter: {error}");
        vec![]
    });
    for notice in &mut notices {
        notice.id = format!("{part}:{}", notice.id);
        notice.kind = format!("{part}:{}", notice.kind);
    }
    notices
}

/// A notice the way its part made it.
fn own(lookout: &dyn Lookout, notice: &Notice) -> Notice {
    let strip = |name: &str| name.get(lookout.id().len() + 1..).unwrap_or_default().to_owned();
    Notice { id: strip(&notice.id), kind: strip(&notice.kind), ..notice.clone() }
}

async fn tell(lookout: &dyn Lookout, asked: &Asked, notice: &Notice, reaction: Reaction) {
    if let Err(error) = in_time(lookout.reacted(asked, &own(lookout, notice), reaction)).await {
        tracing::warn!("{} did not take in what somebody did with a notice: {error}", lookout.id());
    }
}

async fn in_time<T>(answer: Answer<'_, T>) -> Result<T, String> {
    let late = |_| Err("This takes too long at the moment".into());
    tokio::time::timeout(PATIENCE, answer).await.unwrap_or_else(late)
}
