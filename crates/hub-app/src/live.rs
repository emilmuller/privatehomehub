//! What goes on right now and matters whatever program somebody uses: an event that is about to start, files on their
//! way, the screenshot they just took. The desktop shows it as a small pill at the edge of the screen, and our own windows
//! say it below their page, where it covers nothing. A nudge says that something happened, and this says how it stands, so
//! it changes while it is there and goes away by itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Global, ObjectFit, RenderImage, SharedString, WindowId, div, img, px};
use hub_tasks::Instant;
use hub_ui::{ActiveStyle, Button, Icon, Picture, progress_ring, share_ring};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::{
    Account, Says, all_doing,
    below::is_said_below,
    doing::{Doing, when_doing},
    own_folder,
    windows::{has_home_window, has_in_view, is_looked_at},
};

type Then = Rc<dyn Fn(&mut App)>;

/// What it is about. People can turn each of them off on a computer, except for the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveAbout {
    Events,
    /// What takes long.
    Progress,
    Screenshots,
    /// The verification codes that other services send by mail.
    Codes,
    /// That others see where this person is.
    Location,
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

/// Draws it this wide.
pub fn front_of(front: &Front, width: f32, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let content = match front {
        Front::Icon(icon) => icon.size(px(width * 0.86)).painted().into_any_element(),
        Front::Emoji(emoji) => Picture::new(emoji).size(px(width * 0.86)).into_any_element(),
        Front::Share(Some(share)) => share_ring(*share, px(width * 0.8), c.accent_text).into_any_element(),
        Front::Share(None) => progress_ring("goes-on", px(width * 0.8), cx).into_any_element(),
        // Wider than it is high, as most of them are.
        Front::Picture(picture) => {
            let (wide, high) = (width * 1.7, width * 1.2);
            let picture = img(picture.clone()).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover);
            let frame = div().flex_none().w(px(wide)).h(px(high)).rounded(px(6.)).border_1().border_color(c.divider);
            return frame.child(picture).into_any_element();
        }
    };
    div().flex().flex_none().items_center().justify_center().size(px(width)).child(content).into_any_element()
}

/// Something to do about it, as a button.
#[derive(Clone)]
pub struct Deed {
    pub name: SharedString,
    pub icon: Option<Icon>,
    pub then: Then,
}

impl Deed {
    /// The first one says its name, because that is what most people want.
    pub fn button(&self, of: &SharedString, index: usize) -> Button {
        let Self { name, icon, .. } = self;
        let id = SharedString::from(format!("{of} {name}"));
        let button = match icon {
            Some(icon) if index > 0 => Button::icon_only(id, *icon, name.clone()),
            Some(icon) => Button::new(id, name.clone()).icon(*icon),
            None => Button::new(id, name.clone()),
        };
        button.small()
    }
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
    /// Home says it as well, so it is only there while that is not open.
    pub only_without_home: bool,
    /// The [`Section::id`](crate::Section::id) of a page that says it as well, so whoever looks at that doesn't see it here.
    pub place: Option<&'static str>,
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
            only_without_home: false,
            place: None,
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
    kept: Kept,
}

/// What this person has chosen on this computer.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    off: BTreeSet<LiveAbout>,
    /// Those that somebody closed, what they were about, and when. They do not come back, also when the app starts again.
    closed: BTreeMap<SharedString, (LiveAbout, Timestamp)>,
}

impl Kept {
    /// Nothing goes on for longer than that, so whatever is called the same later is another one.
    const REMEMBERED: SignedDuration = SignedDuration::from_hours(24);

    fn read(cx: &App) -> Self {
        let read = || serde_json::from_slice(&fs::read(file(cx)?).ok()?).ok();
        let mut kept: Self = read().unwrap_or_default();
        kept.closed.retain(|_, (_, at)| Timestamp::now().duration_since(*at) < Self::REMEMBERED);
        kept
    }
}

impl Global for All {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(All::default());
    when_doing(follow_doing, cx);
}

/// From now on, it goes by what the person who has come in wants.
pub(crate) fn enter(cx: &mut App) {
    let kept = Kept::read(cx);
    cx.set_global(All { kept, ..All::default() });
}

/// Nobody sees what was meant for somebody else.
pub(crate) fn forget(cx: &mut App) {
    cx.set_global(All::default());
}

/// Shows it, or how it stands now. It can be called as often as you like.
pub fn show_live(live: Live, cx: &mut App) {
    let kept = &cx.global::<All>().kept;
    if !Account::is_in(cx) || kept.closed.contains_key(&live.id) || kept.off.contains(&live.about) {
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
    // The next one with the same id is something new if this one was only there for a moment.
    let closed = cx.global::<All>().shown.iter().find(|shown| shown.live.id == *id && shown.live.stays);
    if let Some(about) = closed.map(|shown| shown.live.about) {
        cx.global_mut::<All>().kept.closed.insert(id.clone(), (about, Timestamp::now()));
        write(cx);
    }
    end_live(id, cx);
}

/// Everything that goes on, the oldest first.
pub fn all_live(cx: &App) -> Vec<Shown> {
    cx.global::<All>().shown.clone()
}

/// What the pill says right now. What stays is not there while somebody uses one of our windows, because that says it below
/// its page.
pub fn live_in_pill(cx: &App) -> Vec<Shown> {
    let is_below = is_said_below(cx);
    let mut all = all_live(cx);
    all.retain(|Shown { live, .. }| {
        !(live.stays && is_below) && is_needed(live, cx) && !live.place.is_some_and(|place| is_looked_at(place, cx))
    });
    all
}

/// What this window says below its page. What is only there for a moment is in the pill, also above our windows.
pub(crate) fn live_below(window: WindowId, cx: &App) -> Vec<Live> {
    let Some(all) = cx.try_global::<All>() else { return vec![] };
    let is_here = |live: &Live| live.place.is_some_and(|place| has_in_view(window, place, cx));
    let all = all.shown.iter().map(|shown| &shown.live);
    all.filter(|live| live.stays && is_needed(live, cx) && !is_here(live)).cloned().collect()
}

fn is_needed(live: &Live, cx: &App) -> bool {
    !(live.only_without_home && has_home_window(cx))
}

/// Whether there is something to see here, now or once somebody looks at something else.
pub fn has_live(cx: &App) -> bool {
    !cx.global::<All>().shown.is_empty()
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
    !cx.global::<All>().kept.off.contains(&about)
}

pub fn choose_live(about: LiveAbout, shows: bool, cx: &mut App) {
    let all = cx.global_mut::<All>();
    if shows {
        all.kept.off.remove(&about);
    } else {
        all.kept.off.insert(about);
        all.shown.retain(|shown| shown.live.about != about);
    }
    write(cx);
    follow_doing(cx);
}

fn write(cx: &App) {
    let write = || {
        let file = file(cx).ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::write(file, serde_json::to_vec_pretty(&cx.global::<All>().kept)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "what to show live could not be saved");
    }
}

fn file(cx: &App) -> Option<PathBuf> {
    Some(own_folder(cx)?.join("live.json"))
}

fn follow_doing(cx: &mut App) {
    let now = all_doing(cx);
    let is_over = |shown: &Shown| {
        shown.live.about == LiveAbout::Progress
            && shown.live.only_without_home
            && !now.iter().any(|doing| shown.live.id == doing.id)
    };
    if cx.global::<All>().shown.iter().any(is_over) {
        cx.global_mut::<All>().shown.retain(|shown| !is_over(shown));
    }
    // The next upload is another one, also if somebody has closed the last.
    let is_closed = |id: &SharedString, about| about != LiveAbout::Progress || now.iter().any(|doing| *id == doing.id);
    if !cx.global::<All>().kept.closed.iter().all(|(id, (about, _))| is_closed(id, *about)) {
        cx.global_mut::<All>().kept.closed.retain(|id, (about, _)| is_closed(id, *about));
    }
    for Doing { id, name, words, share, place, open } in now {
        let live = Live {
            short: share.map_or_else(|| "…".into(), |share| format!("{:.0} %", share * 100.).into()),
            large_for: Duration::from_secs(4),
            stays: true,
            only_without_home: true,
            place: Some(place),
            ..Live::new(id, LiveAbout::Progress, Front::Share(share), Says::openly(name, words), move |cx| open(cx))
        };
        show_live(live, cx);
    }
}
