//! New posts on their way to the hub. Each is a card on the page from the moment somebody presses Post. Photos from this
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
use gpui_kit::{App, Context, Entity, SharedString, Task};
use hub_app::{Account, failure, keep, online};
use hub_client::{
    Error,
    protocol::{NewPost, Post, Talk, Who},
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
    /// Other homes that see it too.
    pub homes: Vec<Uuid>,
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
            at: self.at,
            edited: false,
            homes: self.draft.homes.clone(),
            is_mine: true,
            is_new: false,
            talk: Talk::default(),
        }
    }
}

/// All of them, the newest first, each with the work on it, which stops when that is dropped. They go on while somebody
/// looks at something else.
pub struct Outbox(Vec<(Leaving, Option<Task<()>>)>);

/// How long one stays after it has arrived.
const STAYS: Duration = Duration::from_secs(30);

impl Outbox {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self(Vec::new()))
    }

    pub fn all(&self) -> Vec<Leaving> {
        self.0.iter().map(|(leaving, _)| leaving.clone()).collect()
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
        let Some(leaving) = self.find(id) else { return };
        let shots = leaving.draft.shots.clone();
        let (load, all) =
            bring_all(&shots, move |this: &mut Self| Some(&mut this.find_mut(id)?.0.draft.shots), cx);
        let work = cx.spawn(async move |this, cx| {
            let answer = match all.await {
                Ok(()) => {
                    let asked = this.update(cx, |this, cx| {
                        let Draft { id, text, shots, homes } = this.find(id)?.draft.clone();
                        let new = NewPost { id: Some(id), text, photos: ids(&shots), homes, at: None };
                        let session = Account::session(cx);
                        Some(online(cx, async move { session.write_post(&new).await }))
                    });
                    let Ok(Some(asked)) = asked else { return };
                    asked.await
                }
                Err(error) => Err(error),
            };
            let has_arrived = answer.is_ok();
            let _ = this.update(cx, |this, cx| {
                let state = match answer {
                    Ok(post) => State::Arrived(Box::new(post)),
                    Err(error) => State::Failed(failure(&error, cx)),
                };
                if let Some((leaving, _)) = this.find_mut(id) {
                    leaving.state = state;
                }
                cx.notify();
            });
            if has_arrived {
                cx.background_executor().timer(STAYS).await;
                let _ = this.update(cx, |this, cx| this.take(id, cx));
            }
        });
        if let Some((leaving, doing)) = self.find_mut(id) {
            (leaving.state, *doing) = (State::Leaves(load), Some(work));
        }
        cx.notify();
    }

    /// Takes one out, such as to write it differently.
    pub fn take(&mut self, id: Uuid, cx: &mut Context<Self>) -> Option<Draft> {
        let at = self.0.iter().position(|(leaving, _)| leaving.draft.id == id)?;
        cx.notify();
        Some(self.0.remove(at).0.draft)
    }
}
