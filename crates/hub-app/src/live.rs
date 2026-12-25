//! What goes on right now and matters whatever program somebody uses: an event that is about to start, files on their
//! way, the screenshot they just took. The desktop shows it as a small pill at the edge of the screen. A nudge says that
//! something happened, and this says how it stands, so it changes while it is there and goes away by itself.

use std::{
    collections::BTreeSet,
    fs, io,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Context, Global, RenderImage, SharedString};
use hub_ui::Icon;
use serde::{Deserialize, Serialize};

use crate::{
    Account, Says, all_doing,
    doing::{Doing, when_doing},
    own_folder,
    windows::window_used_last,
};

type Then = Rc<dyn Fn(&mut App)>;

/// What it is about. People can turn each of them off on a computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveAbout {
    Events,
    /// What takes long.
    Progress,
    Screenshots,
    /// The verification codes that other services send by mail.
    Codes,
}

/// What stands in front of it.
#[derive(Clone)]
pub enum Front {
    Icon(Icon),
    Emoji(SharedString),
    /// How far it is, as a part of 1, if anybody knows.
    Share(Option<f32>),
    Picture(Arc<RenderImage>),
}

/// Something to do about it, as a button.
#[derive(Clone)]
pub struct Deed {
    pub name: SharedString,
    pub icon: Option<Icon>,
    pub then: Then,
}

#[derive(Clone)]
pub struct Live {
    /// Another one with the same id takes its place.
    pub id: SharedString,
    pub about: LiveAbout,
    pub front: Front,
    pub says: Says,
    /// All that is left of the words once it is small, such as `12 min`. Nobody learns more from it than that.
    pub short: SharedString,
    /// It is small after a moment, and large again when this changes.
    pub stage: u8,
    /// How long it is large before it gets small.
    pub large_for: Duration,
    /// Whether it stays when it is small, until somebody ends it. The others are gone then.
    pub stays: bool,
    /// What a click on it does.
    pub open: Then,
    /// The first one is what most people want.
    pub deeds: Vec<Deed>,
    /// A file that it stands for, to be dragged into another program.
    pub file: Option<PathBuf>,
    /// The windows of the app say it as well, so it is only there while none is open.
    pub only_without_window: bool,
}

impl Live {
    /// Something that is there for a moment. What stays says so with the rest of its fields.
    pub fn new(
        id: impl Into<SharedString>,
        about: LiveAbout,
        front: Front,
        says: Says,
        open: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            about,
            front,
            says,
            short: "".into(),
            stage: 0,
            large_for: Duration::from_secs(6),
            stays: false,
            open: Rc::new(open),
            deeds: vec![],
            file: None,
            only_without_window: false,
        }
    }
}

/// One that is there, and until when it is large.
#[derive(Clone)]
pub struct Shown {
    pub live: Live,
    pub large_until: Instant,
}

#[derive(Default)]
struct All {
    shown: Vec<Shown>,
    /// Those that somebody closed. They do not come back.
    closed: BTreeSet<SharedString>,
    off: BTreeSet<LiveAbout>,
}

impl Global for All {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(All::default());
    when_doing(follow_doing, cx);
}

/// From now on, it goes by what the person who has come in wants.
pub(crate) fn enter(cx: &mut App) {
    let read = || serde_json::from_slice(&fs::read(file(cx)?).ok()?).ok();
    let off = read().unwrap_or_default();
    cx.set_global(All { off, ..All::default() });
}

/// Nobody sees what was meant for somebody else.
pub(crate) fn forget(cx: &mut App) {
    cx.set_global(All::default());
}

/// Shows it, or how it stands now. It can be called as often as you like.
pub fn show_live(live: Live, cx: &mut App) {
    let all = cx.global::<All>();
    if !Account::is_in(cx) || all.closed.contains(&live.id) || all.off.contains(&live.about) {
        return;
    }
    let all = cx.global_mut::<All>();
    match all.shown.iter_mut().find(|shown| shown.live.id == live.id) {
        Some(shown) => {
            if shown.live.stage != live.stage {
                shown.large_until = Instant::now() + live.large_for;
            }
            shown.live = live;
        }
        None => all.shown.push(Shown { large_until: Instant::now() + live.large_for, live }),
    }
}

/// It is over.
pub fn end_live(id: &str, cx: &mut App) {
    if cx.global::<All>().shown.iter().any(|shown| shown.live.id == id) {
        cx.global_mut::<All>().shown.retain(|shown| shown.live.id != id);
    }
}

/// Somebody does not want to see it any more.
pub fn close_live(id: &SharedString, cx: &mut App) {
    let all = cx.global_mut::<All>();
    // The next one with the same id is something new if this one was only there for a moment.
    if all.shown.iter().any(|shown| shown.live.id == *id && shown.live.stays) {
        all.closed.insert(id.clone());
    }
    end_live(id, cx);
}

/// Everything that there is to see right now, the oldest first.
pub fn all_live(cx: &App) -> Vec<Shown> {
    let has_windows = window_used_last(cx).is_some();
    let is_seen = |shown: &&Shown| !(has_windows && shown.live.only_without_window);
    cx.global::<All>().shown.iter().filter(is_seen).cloned().collect()
}

/// Draws a view again whenever something begins, changes or ends.
pub fn on_live<T: 'static>(cx: &mut Context<T>) {
    cx.observe_global::<All>(|_, cx| cx.notify()).detach();
}

/// The same for something that is not a view.
pub fn when_live(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<All>(then).detach();
}

pub fn shows_live(about: LiveAbout, cx: &App) -> bool {
    !cx.global::<All>().off.contains(&about)
}

pub fn choose_live(about: LiveAbout, shows: bool, cx: &mut App) {
    let all = cx.global_mut::<All>();
    if shows {
        all.off.remove(&about);
    } else {
        all.off.insert(about);
        all.shown.retain(|shown| shown.live.about != about);
    }
    let write = || {
        let file = file(cx).ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::write(file, serde_json::to_vec_pretty(&cx.global::<All>().off)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "what to show live could not be saved");
    }
    follow_doing(cx);
}

fn file(cx: &App) -> Option<PathBuf> {
    Some(own_folder(cx)?.join("live.json"))
}

fn follow_doing(cx: &mut App) {
    let now = all_doing(cx);
    let is_over = |shown: &Shown| shown.live.only_without_window && !now.iter().any(|doing| shown.live.id == doing.id);
    if cx.global::<All>().shown.iter().any(is_over) {
        cx.global_mut::<All>().shown.retain(|shown| !is_over(shown));
    }
    for Doing { id, name, words, share, open, .. } in now {
        let live = Live {
            short: share.map_or_else(|| "…".into(), |share| format!("{:.0} %", share * 100.).into()),
            large_for: Duration::from_secs(4),
            stays: true,
            only_without_window: true,
            ..Live::new(id, LiveAbout::Progress, Front::Share(share), Says::openly(name, words), move |cx| open(cx))
        };
        show_live(live, cx);
    }
}
