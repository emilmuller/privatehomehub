//! New posts and notes on their way to the hub. Each is a card on the page from the moment somebody presses Post. Photos from this
//! computer leave it only then, so nobody sees what somebody only tried.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::{StreamExt, stream};
use gpui_kit::{App, Context, Entity, Global, SharedString, Task};
use hub_app::{Account, HubIs, failure, keep, online, stay_on};
use hub_client::{
    Error,
    protocol::{NewNote, NewPost, Note, NoteEnd, NoteStays, Post, Talk, Who},
};
use hub_files_ui::{Here, Shot, bring_home};
use jiff::Timestamp;
use uuid::Uuid;

/// Files that go to the hub at the same time.
const AT_ONCE: usize = 3;

/// What somebody wrote.
#[derive(Clone)]
pub struct Draft {
    pub id: Uuid,
    pub text: String,
    pub shots: Vec<Shot>,
    /// Other homes that see it too. None for a note.
    pub homes: Vec<Uuid>,
    /// It goes on the wall.
    pub note: Option<NewLook>,
}

/// What somebody chose for a note.
#[derive(Clone)]
pub struct NewLook {
    pub color: String,
    pub stays: NoteStays,
}

/// How far the photos of a post are.
#[derive(Clone, Default)]
pub struct Load(HashMap<Uuid, (u64, Arc<AtomicU64>)>);

impl Load {
    fn new(shots: &[Shot]) -> Self {
        Self(here(shots).map(|shot| (shot.id, (shot.size, Arc::default()))).collect())
    }

    /// The part of all bytes that has arrived. `None` if there is nothing to bring.
    pub fn share(&self) -> Option<f32> {
        let whole: u64 = self.0.values().map(|(size, _)| size).sum();
        let sent: u64 = self.0.values().map(|(_, sent)| sent.load(Ordering::Relaxed)).sum();
        (whole > 0).then(|| (sent as f64 / whole as f64).min(1.) as f32)
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }
}

fn here(shots: &[Shot]) -> impl Iterator<Item = &Arc<Here>> {
    shots.iter().filter_map(|shot| match shot {
        Shot::Here(here) => Some(here),
        Shot::Hub(_) => None,
    })
}

/// Brings home what is still on this computer. `place` finds the photos in the view, where each one that has arrived takes
/// the place of the one it came from. So whoever tries again after a failure only waits for the rest.
pub fn bring_all<V: 'static>(
    shots: &[Shot],
    place: impl Fn(&mut V) -> Option<&mut Vec<Shot>> + 'static,
    cx: &mut Context<V>,
) -> (Load, Task<Result<(), Error>>) {
    let load = Load::new(shots);
    let all: Vec<_> = here(shots).map(|here| (here.clone(), load.0[&here.id].1.clone())).collect();
    let task = cx.spawn(async move |this, cx| {
        let starts = cx.clone();
        let bring = |(here, sent): (Arc<Here>, _)| {
            let answer = starts.update(|cx| bring_home(&here, sent, cx));
            async move { (here.id, answer.await) }
        };
        let mut arriving = stream::iter(all).map(bring).buffer_unordered(AT_ONCE);
        while let Some((id, answer)) = arriving.next().await {
            let photo = answer?;
            let _ = this.update(cx, |this, cx| {
                if let Some(shot) = place(this).and_then(|shots| shots.iter_mut().find(|shot| shot.id() == id)) {
                    *shot = Shot::Hub(photo);
                }
                cx.notify();
            });
        }
        Ok(())
    });
    (load, task)
}

/// The photos in a post, once all of them are on the hub.
pub fn ids(shots: &[Shot]) -> Vec<Uuid> {
    shots.iter().map(Shot::id).collect()
}

#[derive(Clone)]
pub enum State {
    Leaves(Load),
    /// The hub does not answer. It goes on by itself once the hub is back.
    Waits,
    /// The hub has it. It stays here for a while, until every page has heard of it too.
    Arrived(Box<Post>),
    Failed(SharedString),
}

#[derive(Clone)]
pub struct Leaving {
    pub draft: Draft,
    pub at: Timestamp,
    pub state: State,
}

impl Leaving {
    /// The post as its author sees it already.
    pub fn as_post(&self, cx: &App) -> Post {
        if let State::Arrived(post) = &self.state {
            return (**post).clone();
        }
        let me = &cx.global::<Account>().me.person;
        Post {
            id: self.draft.id,
            author: Who { id: me.id, name: me.name.clone(), home: None },
            text: self.draft.text.clone(),
            photos: Vec::new(),
            extras: Vec::new(),
            at: self.at,
            edited: false,
            homes: self.draft.homes.clone(),
            is_mine: true,
            is_new: false,
            talk: Talk::default(),
            note: self.draft.note.as_ref().map(|note| {
                let (until, chosen_by) = match note.stays {
                    NoteStays::Automatically => (None, NoteEnd::Undecided),
                    NoteStays::Until(until) => (Some(until), NoteEnd::Person),
                    NoteStays::UntilRemoved => (None, NoteEnd::Person),
                };
                let (color, why) = (note.color.clone(), String::new());
                Note { color, until, chosen_by, why, removed_at: None, removed_by: None }
            }),
        }
    }
}

/// All of them, the newest first, each with the work on it, which stops when that is dropped. They go on while somebody
/// looks at something else.
pub struct Outbox(Vec<(Leaving, Option<Task<()>>)>);

/// What had not arrived yet when somebody last left the app, such as because it locked, for each user. Only in memory, like
/// what people have begun to write.
#[derive(Default)]
struct Unsent(HashMap<Uuid, Vec<Draft>>);

impl Global for Unsent {}

/// How long one stays after it has arrived.
const STAYS: Duration = Duration::from_secs(30);
/// Between two looks whether the hub is back.
const PAUSE: Duration = Duration::from_secs(2);

impl Outbox {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let me = cx.global::<Account>().me.user_id;
            let unsent = cx.default_global::<Unsent>().0.remove(&me).unwrap_or_default();
            let mut this = Self(Vec::new());
            for draft in unsent.into_iter().rev() {
                this.send(draft, cx);
            }
            this
        })
    }

    /// Whoever leaves the app now finds what has not arrived when they come back.
    fn remember(&self, cx: &mut App) {
        let has_arrived = |leaving: &Leaving| matches!(leaving.state, State::Arrived(_));
        let unsent = self.0.iter().map(|(leaving, _)| leaving).filter(|leaving| !has_arrived(leaving));
        let unsent = unsent.map(|leaving| leaving.draft.clone()).collect();
        let me = cx.global::<Account>().me.user_id;
        cx.default_global::<Unsent>().0.insert(me, unsent);
    }

    /// Without the notes, which are on the wall.
    pub fn posts(&self) -> Vec<Leaving> {
        let all = self.0.iter().map(|(leaving, _)| leaving);
        all.filter(|leaving| leaving.draft.note.is_none()).cloned().collect()
    }

    pub fn notes(&self) -> impl Iterator<Item = &Leaving> {
        self.0.iter().map(|(leaving, _)| leaving).filter(|leaving| leaving.draft.note.is_some())
    }

    fn find(&self, id: Uuid) -> Option<&Leaving> {
        self.0.iter().map(|(leaving, _)| leaving).find(|leaving| leaving.draft.id == id)
    }

    fn find_mut(&mut self, id: Uuid) -> Option<&mut (Leaving, Option<Task<()>>)> {
        self.0.iter_mut().find(|(leaving, _)| leaving.draft.id == id)
    }

    pub fn send(&mut self, draft: Draft, cx: &mut Context<Self>) {
        let id = draft.id;
        let state = State::Leaves(Load::default());
        self.0.insert(0, (Leaving { draft, at: Timestamp::now(), state }, None));
        self.try_again(id, cx);
    }

    pub fn try_again(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let work = cx.spawn(async move |this, cx| {
            loop {
                let awake = cx.update(|cx| stay_on("Posting", false, cx));
                let Ok(Some(photos)) = this.update(cx, |this, cx| this.bring_photos(id, cx)) else { return };
                let answer = match photos.await {
                    Ok(()) => {
                        let Ok(Some(answer)) = this.update(cx, |this, cx| this.write(id, cx)) else { return };
                        answer.await
                    }
                    Err(error) => Err(error),
                };
                drop(awake);
                match answer {
                    Ok(post) => {
                        let _ = this.update(cx, |this, cx| this.is_now(id, State::Arrived(Box::new(post)), cx));
                        cx.background_executor().timer(STAYS).await;
                        let _ = this.update(cx, |this, cx| this.take(id, cx));
                        return;
                    }
                    Err(Error::Unreachable) => {
                        let _ = this.update(cx, |this, cx| this.is_now(id, State::Waits, cx));
                        loop {
                            cx.background_executor().timer(PAUSE).await;
                            if cx.update(|cx| *cx.global::<HubIs>() == HubIs::There) {
                                break;
                            }
                        }
                    }
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| this.is_now(id, State::Failed(failure(&error, cx)), cx));
                        return;
                    }
                }
            }
        });
        if let Some((_, doing)) = self.find_mut(id) {
            *doing = Some(work);
        }
    }

    fn bring_photos(&mut self, id: Uuid, cx: &mut Context<Self>) -> Option<Task<Result<(), Error>>> {
        let shots = self.find(id)?.draft.shots.clone();
        let (load, all) = bring_all(&shots, move |this: &mut Self| Some(&mut this.find_mut(id)?.0.draft.shots), cx);
        self.is_now(id, State::Leaves(load), cx);
        Some(all)
    }

    fn write(&self, id: Uuid, cx: &App) -> Option<Task<Result<Post, Error>>> {
        let Draft { id, text, shots, homes, note } = self.find(id)?.draft.clone();
        let (id, photos, session) = (Some(id), ids(&shots), Account::session(cx));
        Some(match note {
            Some(NewLook { color, stays }) => {
                let new = NewNote { id, text, photos, color: Some(color), stays, at: None };
                online(cx, async move { session.write_note(&new).await })
            }
            None => {
                let new = NewPost { id, text, photos, homes, at: None };
                online(cx, async move { session.write_post(&new).await })
            }
        })
    }

    fn is_now(&mut self, id: Uuid, state: State, cx: &mut Context<Self>) {
        if let Some((leaving, _)) = self.find_mut(id) {
            leaving.state = state;
        }
        self.remember(cx);
        cx.notify();
    }

    /// Takes one out, such as to write it differently.
    pub fn take(&mut self, id: Uuid, cx: &mut Context<Self>) -> Option<Draft> {
        let at = self.0.iter().position(|(leaving, _)| leaving.draft.id == id)?;
        let (taken, _) = self.0.remove(at);
        self.remember(cx);
        cx.notify();
        Some(taken.draft)
    }
}
