//! What the hub noticed for somebody: that nobody is free to fetch a child, that a letter waits, that a chore is late.
//!
//! Every part of the hub can notice something. It implements [`Lookout`], and says what is the matter for one person at
//! the moment they look. No model is asked, so looking is cheap and never out of date. [`Notices`] puts what they all
//! found in one order, leaves out what the person has waved off, and learns from it. When a part cannot answer for a
//! moment, what it said last stands in for it.

mod asked;
mod difference;
mod memory;
mod order;
mod routes;
mod store;

use std::{collections::HashSet, pin::Pin, sync::Arc, time::Duration};

use futures::future::join_all;
use hub_home::{Home, HomeError, PrivateHomes, Reading};
use hub_live::{Live, Moment, To};
use hub_protocol::notices::{Does, NOTICES, Notice, NoticeKind, PressNotice, Pressed, TakeBack, WantNotices};
use hub_web::SignedIn;
use jiff::civil::Date;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use uuid::Uuid;

pub use asked::{Asked, Here, NIGHT};
pub use difference::Difference;
pub use memory::Memory;
pub use routes::router;
use store::Store;

/// Longer than this, nobody waits for one of the parts.
const PATIENCE: Duration = Duration::from_secs(5);
/// Until the apps look again after a part had trouble.
const RECOVERY: Duration = Duration::from_secs(5);

/// An error is a sentence for people.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// A part of the hub that notices things.
pub trait Lookout: Send + Sync + 'static {
    /// Never changes, because people's choices remember it. Such as `letters`.
    fn id(&self) -> &'static str;

    /// Whether people can see what it says in a browser, and do something about it there or with the assistant. Not if it
    /// is about who got into their account, because that may be whoever sits at the browser.
    fn speaks_in_browsers(&self) -> bool {
        true
    }

    /// Everything that is the matter for one person now. It may only use what they can see themselves. It is asked again
    /// at every change, so it should be quick, and it never asks a model.
    ///
    /// [`Notice::id`] and [`Notice::kind`] are names of its own. The name of the part is put in front of them later.
    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>>;

    /// The same for days that [`look`](Self::look) does not reach, because somebody is about to change something then. Only
    /// for a part whose notices belong to days.
    fn look_ahead<'a>(&'a self, _: &'a Asked, _from: Date, _until: Date) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { Ok(vec![]) })
    }

    /// Somebody pressed one of the buttons. It is always one that is on the notice at this moment.
    fn press<'a>(&'a self, _: &'a Asked, _: &'a Notice, _with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async { Err("This isn't available here".into()) })
    }

    /// Takes back what a press did. `with` is [`Pressed::back`], but it has been on a computer of theirs, so anything can
    /// be in it.
    fn take_back<'a>(&'a self, _: &'a Asked, _with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async { Err("This can't be undone here".into()) })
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
    memory: Arc<Memory<Notice>>,
    waiting: Waiting,
}

/// The accounts whose apps are about to be told to look again.
#[derive(Clone, Default)]
struct Waiting(Arc<Mutex<HashSet<Uuid>>>);

impl Waiting {
    /// Whether nobody has begun to wait for this account. Whoever does ends it with [`end`](Self::end).
    fn begin(&self, user: Uuid) -> bool {
        self.0.lock().insert(user)
    }

    fn end(&self, user: Uuid) {
        self.0.lock().remove(&user);
    }
}

/// Puts the tables of this feature into the hub's database.
pub async fn furnish(home: &Home) -> Result<()> {
    store::TABLES.furnish(home).await?;
    home.leave_out_of_changes(&["notices", "notice_kinds"]).await?;
    // Going back to a restore point does not tell anybody again what they have read.
    Ok(home.follows_elsewhere(&["notices"], &[]).await?)
}

impl Notices {
    /// Begins with nobody on the lookout, because the parts that notice something may need this first.
    pub fn new(private: PrivateHomes, live: Live) -> Self {
        let memory = Arc::new(Memory::new(live.clone()));
        Self { lookouts: Arc::default(), private, live, memory, waiting: Waiting::default() }
    }

    pub fn add(&self, lookout: impl Lookout) {
        self.lookouts.write().push(Arc::new(lookout));
    }

    fn lookouts(&self) -> Vec<Arc<dyn Lookout>> {
        self.lookouts.read().clone()
    }

    /// Tells the apps to look again, for what is not in a table that speaks for itself.
    pub fn changed(&self, to: To) {
        self.live.tell(to, NOTICES);
    }

    /// What is the matter for somebody now, the most important first. For the few that belong in front, see
    /// [`in_front`](hub_protocol::notices::in_front).
    pub async fn of(&self, asked: &Asked) -> Result<Vec<Notice>> {
        Reading::once(asked.share("notices", self.look_around(asked))).await.map(Arc::unwrap_or_clone)
    }

    async fn look_around(&self, asked: &Asked) -> Result<Vec<Notice>> {
        let lookouts = self.lookouts();
        let moment = self.memory.moment(asked);
        let looks = lookouts.iter().map(|lookout| look(&**lookout, asked));
        let (found, store) = futures::join!(join_all(looks), self.store(asked.user));
        let known = store?.known().await?;
        let mut notices = Vec::new();
        for (lookout, answer) in lookouts.iter().zip(found) {
            let (found, is_sure) = recall(&self.memory, lookout.id(), asked, moment, answer);
            notices.extend(found);
            if !is_sure {
                self.look_again(asked.user);
            }
        }
        Ok(order::arrange(notices, &known, asked.now))
    }

    /// Nothing else would tell the apps when a part is over its trouble.
    fn look_again(&self, user: Uuid) {
        if self.waiting.begin(user) {
            let (waiting, live) = (self.waiting.clone(), self.live.clone());
            tokio::spawn(async move {
                tokio::time::sleep(RECOVERY).await;
                waiting.end(user);
                live.look_again(To::User(user), NOTICES);
            });
        }
    }

    pub async fn press(&self, asked: &Asked, press: &PressNotice) -> Result<Pressed> {
        let (lookout, notice) = self.find(asked, &press.id).await?.ok_or(NoticeError::Gone)?;
        let pressed = match &press.with {
            Some(with) => {
                let offers = |does: &Does| matches!(does, Does::Touch(offered) if offered == with);
                if !notice.presses.iter().any(|press| offers(&press.does)) {
                    return Err(NoticeError::Gone);
                }
                let own = own(&*lookout, &notice);
                let pressed = in_time(lookout.press(asked, &own, with)).await.map_err(NoticeError::Invalid)?;
                self.memory.retain(asked, lookout.id(), |other| other.id != notice.id);
                pressed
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
        let found = match self.find(asked, id).await {
            // It is not acted upon, so what the part said last is good enough.
            Err(NoticeError::Invalid(why)) => Some(self.remember(asked, id).ok_or(NoticeError::Invalid(why))?),
            found => found?,
        };
        let Some((lookout, notice)) = found else { return Ok(()) };
        self.store(asked.user).await?.wave_off(&notice).await?;
        tell(&*lookout, asked, &notice, Reaction::WavedOff).await;
        Ok(())
    }

    pub async fn bring_back(&self, asked: &Asked, id: &str) -> Result<()> {
        self.store(asked.user).await?.bring_back(id).await?;
        // It is back already. This is only for what the part may learn from it.
        if let Ok(Some((lookout, notice))) = self.find(asked, id).await {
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
        Ok(Store::new(self.private.open(user).await?.home))
    }

    /// Leaves out what is not for somebody on this device. Every route that answers with notices does this.
    pub fn keep_for(&self, me: &SignedIn, notices: &mut Vec<Notice>) {
        notices.retain(|notice| self.is_for(me, &notice.id));
    }

    /// Whether this one, or this kind, is for somebody on this device.
    fn is_for(&self, me: &SignedIn, id: &str) -> bool {
        me.is_on_own_device() || self.lookout_of(id).is_none_or(|lookout| lookout.speaks_in_browsers())
    }

    fn lookout_of(&self, id: &str) -> Option<Arc<dyn Lookout>> {
        let (part, _) = id.split_once(':')?;
        self.lookouts().into_iter().find(|lookout| lookout.id() == part)
    }

    /// Asks its part whether it is still the matter, so that nobody can press what is not offered to them.
    async fn find(&self, asked: &Asked, id: &str) -> Result<Option<(Arc<dyn Lookout>, Notice)>> {
        let Some(lookout) = self.lookout_of(id) else { return Ok(None) };
        let notices = look(&*lookout, asked).await.map_err(NoticeError::Invalid)?;
        Ok(notices.into_iter().find(|notice| notice.id == id).map(|notice| (lookout, notice)))
    }

    /// The same without asking. It may have been settled in the meantime.
    fn remember(&self, asked: &Asked, id: &str) -> Option<(Arc<dyn Lookout>, Notice)> {
        let lookout = self.lookout_of(id)?;
        let notice = self.memory.last(asked, lookout.id())?.into_iter().find(|notice| notice.id == id)?;
        Some((lookout, notice))
    }
}

/// What one part found, with its name in front of the ids.
async fn look(lookout: &dyn Lookout, asked: &Asked) -> Result<Vec<Notice>, String> {
    Ok(named(lookout.id(), in_time(lookout.look(asked)).await?))
}

fn named(part: &str, mut notices: Vec<Notice>) -> Vec<Notice> {
    for notice in &mut notices {
        notice.id = format!("{part}:{}", notice.id);
        notice.kind = format!("{part}:{}", notice.kind);
    }
    notices
}

/// A part that has trouble must not cost people the rest, and its own cards stay where they are for a while. The answer
/// also says whether this is final. If not, it is worth looking again soon.
fn recall(
    memory: &Memory<Notice>,
    part: &'static str,
    asked: &Asked,
    moment: Moment,
    answer: Result<Vec<Notice>, String>,
) -> (Vec<Notice>, bool) {
    match answer {
        Ok(notices) => {
            memory.keep(asked, part, moment, &notices);
            (notices, true)
        }
        Err(error) => {
            tracing::warn!("{part} cannot say what is the matter: {error}");
            let last = memory.last(asked, part);
            let is_sure = last.is_none();
            (last.unwrap_or_default(), is_sure)
        }
    }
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
    let late = |_| Err("This is taking too long right now".into());
    tokio::time::timeout(PATIENCE, answer).await.unwrap_or_else(late)
}

#[cfg(test)]
mod tests {
    use hub_protocol::notices::Weight;
    use jiff::{Timestamp, ToSpan, tz::TimeZone};

    use super::*;

    fn asked(user: Uuid, minute: i64) -> Asked {
        let now = Timestamp::UNIX_EPOCH + minute.minutes();
        Asked { user, person: user, now, zone: TimeZone::UTC, clock_24: true }
    }

    fn notice(id: &str) -> Notice {
        Notice {
            id: id.into(),
            kind: "late".into(),
            icon: "🧹".into(),
            title: "The kitchen waits".into(),
            text: String::new(),
            weight: Weight::Note,
            at: None,
            people: vec![],
            private: false,
            about: None,
            opens: None,
            presses: vec![],
        }
    }

    /// What somebody sees, and whether that is final.
    fn seen(memory: &Memory<Notice>, asked: &Asked, answer: Result<&[&str], &str>) -> (Vec<String>, bool) {
        let answer = answer.map(|ids| ids.iter().map(|id| notice(id)).collect()).map_err(str::to_owned);
        let (notices, is_sure) = recall(memory, "chores", asked, memory.moment(asked), answer);
        (notices.into_iter().map(|notice| notice.id).collect(), is_sure)
    }

    #[test]
    fn what_a_part_said_stays_while_it_has_trouble_but_not_for_long() {
        let (memory, bob) = (Memory::new(Live::default()), Uuid::from_u128(1));
        let trouble = Err("the database is away");
        assert_eq!(
            seen(&memory, &asked(bob, 0), Ok(&["dishes", "bins"])),
            (vec!["dishes".into(), "bins".into()], true)
        );
        assert_eq!(seen(&memory, &asked(bob, 1), trouble), (vec!["dishes".into(), "bins".into()], false));
        // The next answer counts, also if it is that nothing is the matter any more.
        assert_eq!(seen(&memory, &asked(bob, 2), Ok(&[])), (vec![], true));
        assert_eq!(seen(&memory, &asked(bob, 3), trouble), (vec![], false));

        seen(&memory, &asked(bob, 4), Ok(&["dishes"]));
        assert_eq!(seen(&memory, &asked(bob, 8), trouble), (vec!["dishes".into()], false));
        assert_eq!(seen(&memory, &asked(bob, 9), trouble), (vec![], true));
    }

    #[test]
    fn a_part_that_never_answered_is_asked_again_for_a_while() {
        let (memory, bob) = (Memory::new(Live::default()), Uuid::from_u128(1));
        assert_eq!(seen(&memory, &asked(bob, 0), Err("not yet")), (vec![], false));
        assert_eq!(seen(&memory, &asked(bob, 4), Err("not yet")), (vec![], false));
        assert_eq!(seen(&memory, &asked(bob, 5), Err("not yet")), (vec![], true));
    }

    #[test]
    fn nobody_is_shown_what_was_said_to_somebody_else() {
        let (memory, bob, alice) = (Memory::new(Live::default()), Uuid::from_u128(1), Uuid::from_u128(2));
        seen(&memory, &asked(bob, 0), Ok(&["a letter"]));
        assert_eq!(seen(&memory, &asked(alice, 0), Err("the database is away")), (vec![], false));
    }

    #[test]
    fn what_somebody_settled_does_not_come_back_while_its_part_has_trouble() {
        let (memory, bob) = (Memory::new(Live::default()), asked(Uuid::from_u128(1), 0));
        seen(&memory, &bob, Ok(&["dishes", "bins"]));
        memory.retain(&bob, "chores", |notice| notice.id != "dishes");
        assert_eq!(seen(&memory, &bob, Err("the database is away")), (vec!["bins".into()], false));
    }

    #[test]
    fn what_was_said_before_something_changed_is_not_shown_any_more() {
        let live = Live::default();
        let (memory, bob, trouble) = (Memory::new(live.clone()), Uuid::from_u128(1), Err("too much to do"));
        seen(&memory, &asked(bob, 0), Ok(&["a present for Bob"]));
        live.look_again(To::User(bob), NOTICES);
        live.tell(To::User(Uuid::from_u128(2)), "events");
        live.tell(To::Everyone, "home_looks");
        assert_eq!(seen(&memory, &asked(bob, 1), trouble), (vec!["a present for Bob".into()], false));
        live.tell(To::Everyone, "events");
        assert_eq!(seen(&memory, &asked(bob, 1), trouble), (vec![], false), "it may be private now");
        assert_eq!(seen(&memory, &asked(bob, 6), trouble), (vec![], true));

        // The part had looked before the change, and answered after it.
        let moment = memory.moment(&asked(bob, 7));
        live.tell(To::Everyone, "events");
        recall(&memory, "chores", &asked(bob, 7), moment, Ok(vec![notice("a present for Bob")]));
        assert_eq!(seen(&memory, &asked(bob, 8), trouble), (vec![], false));
    }

    #[test]
    fn several_apps_that_wait_for_the_same_person_wait_once() {
        let (waiting, bob, alice) = (Waiting::default(), Uuid::from_u128(1), Uuid::from_u128(2));
        assert!(waiting.begin(bob));
        assert!(!waiting.begin(bob));
        assert!(waiting.begin(alice));
        waiting.end(bob);
        assert!(waiting.begin(bob));
    }
}
