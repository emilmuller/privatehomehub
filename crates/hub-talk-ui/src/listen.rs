//! Tells people what others say to them, wherever they are in the app: about something of theirs, or where they said
//! something too.

use std::{
    fs, io,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Context, Entity, Global, SharedString, WeakEntity};
use hub_app::{About, Account, Nudge, Says, line, nudge_all, nudges, on_change, online, own_folder, take_back};
use hub_client::{
    Topic, Topics,
    protocol::{
        Said, SaidSince, TALK,
        notices::{Thing, ThingKind},
    },
};
use hub_written::in_short;
use jiff::Timestamp;
use uuid::Uuid;

use crate::Conversation;

/// Every window has drawn itself again by then.
const DRAWS: Duration = Duration::from_millis(250);

/// Hears what is said about all things of one kind. Something has to [`keep`](hub_app::keep) it.
pub struct Listener {
    about: Topics,
    /// The id of the section that has these things.
    section: &'static str,
    /// What people call one of them, such as “photo”.
    name: &'static str,
    kind: ThingKind,
    open: fn(Uuid, &mut App),
    /// This person knows what was said until then. It is the time of the hub.
    until: Option<Timestamp>,
    is_asking: bool,
    /// Something was said while the hub was still answering.
    asks_again: bool,
}

impl Listener {
    pub fn new(
        about: Topics,
        section: &'static str,
        name: &'static str,
        kind: ThingKind,
        open: fn(Uuid, &mut App),
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self { about, section, name, kind, open, until: None, is_asking: false, asks_again: false };
        this.until = this.file(cx).and_then(|file| fs::read_to_string(file).ok()?.trim().parse().ok());
        this.ask(cx);
        on_change(cx, &[TALK], |this, cx| this.ask(cx));
        this
    }

    /// Where this computer remembers how far somebody is, so that they also hear what was said while it was off.
    fn file(&self, cx: &App) -> Option<PathBuf> {
        Some(own_folder(cx)?.join("heard").join(self.section))
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.is_asking {
            self.asks_again = true;
            return;
        }
        self.is_asking = true;
        let (session, about, until) = (Account::session(cx), self.about, self.until);
        let answer = online(cx, async move { session.said_since(about, until).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_asking = false;
                // The next time something happens, it asks again.
                if let Ok(SaidSince { said, now }) = answer {
                    this.until = Some(now);
                    this.tell(said, cx);
                    if let Err(error) = this.remember(now, cx) {
                        tracing::warn!(%error, "what somebody has heard could not be saved");
                    }
                }
                if std::mem::take(&mut this.asks_again) {
                    this.ask(cx);
                }
            })
        })
        .detach();
    }

    fn remember(&self, now: Timestamp, cx: &App) -> io::Result<()> {
        let file = self.file(cx).ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, now.to_string())
    }

    fn tell(&self, said: Vec<Said>, cx: &mut Context<Self>) {
        if said.is_empty() {
            return;
        }
        // Every conversation that somebody sees draws itself again now, and those need no words.
        let since = Instant::now();
        for conversation in all(cx) {
            conversation.update(cx, |_, cx| cx.notify());
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAWS).await;
            this.update(cx, |this, cx| {
                let news = this.news(&said, |thing| is_seen(thing, since, cx));
                nudge_all(news, cx);
            })
        })
        .detach();
    }

    fn news(&self, said: &[Said], is_seen: impl Fn(Uuid) -> bool) -> Vec<Nudge> {
        let mut news: Vec<Nudge> = Vec::new();
        // The last thing that was said about each.
        for said in said.iter().rev() {
            let (thing, open) = (said.thing, self.open);
            let id = nudge_of(thing);
            if news.iter().any(|other| other.id == id) || is_seen(thing) {
                continue;
            }
            let author = &said.comment.author.name;
            let title = match said.is_mine {
                true => format!("{author} commented on your {}", self.name),
                false => format!("{author} also commented on a {}", self.name),
            };
            news.push(Nudge {
                id,
                about: About::Posts,
                says: Says {
                    everything: line(title.clone(), in_short(&said.comment.text)),
                    name: line(title, ""),
                    nothing: line("New comment", ""),
                },
                open: Rc::new(move |cx| open(thing, cx)),
                or: None,
                thing: Some(Thing::new(self.kind, thing)),
            });
        }
        news.reverse();
        news
    }
}

fn nudge_of(thing: Uuid) -> SharedString {
    format!("said-{thing}").into()
}

/// Every conversation there is, also those that are scrolled out of view.
#[derive(Default)]
struct Open(Vec<WeakEntity<Conversation>>);

impl Global for Open {}

pub(crate) fn opened(conversation: WeakEntity<Conversation>, cx: &mut App) {
    let open = &mut cx.default_global::<Open>().0;
    open.retain(|other| other.upgrade().is_some());
    open.push(conversation);
}

fn all(cx: &App) -> Vec<Entity<Conversation>> {
    cx.try_global::<Open>().into_iter().flat_map(|open| &open.0).filter_map(WeakEntity::upgrade).collect()
}

/// Whether somebody has had it in front of them since then.
fn is_seen(thing: Uuid, since: Instant, cx: &App) -> bool {
    all(cx).iter().any(|conversation| {
        let conversation = conversation.read(cx);
        conversation.about.map(Topic::id) == Some(thing) && conversation.seen.is_some_and(|seen| seen >= since)
    })
}

/// Somebody reads it, so nobody has to tell them.
pub(crate) fn read(thing: Uuid, cx: &mut App) {
    let id = nudge_of(thing);
    if nudges(cx).contains(&id) {
        cx.defer(move |cx| take_back(&id, cx));
    }
}
