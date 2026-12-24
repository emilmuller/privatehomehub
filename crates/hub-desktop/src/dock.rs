//! Everything there is to open, and what of it is pinned to Home.
//!
//! [`all`] lists every feature and every screen that the AI made, from the first day on. [`pinned`] are the ones in the
//! dock, which everybody chooses for themselves. The hub keeps that, so it is the same on all of their computers.

use gpui_kit::{App, Context, Entity, SharedString};
use hub_app::{Account, Badges, Create, Loaded, Section, can_undo, did_not_work, keep, online, own_section};
use hub_client::protocol::screens::Dock as Pinned;
use hub_screens_ui::{SCREEN, Screens};
use hub_ui::Icon;

use crate::sections::{SETTINGS, listed};

/// What is pinned as long as somebody has not chosen: what a family uses every day.
const AT_FIRST: &[&str] = &[
    hub_messages_ui::MESSAGES.id,
    hub_calendar_ui::CALENDAR.id,
    hub_files_ui::PHOTOS.id,
    hub_files_ui::FILES.id,
    hub_posts_ui::POSTS.id,
    hub_chat_ui::ASSISTANT.id,
];

/// Something to open.
#[derive(Clone)]
pub struct Entry {
    /// What [`desk::open`](crate::desk::open) takes.
    pub key: SharedString,
    pub name: SharedString,
    /// What it is for, in a few words.
    pub about: SharedString,
    pub icon: Icon,
    /// How many new things are in it.
    pub waiting: usize,
    /// How to make something new in it, with the section that does.
    pub create: Option<(&'static str, Create)>,
    /// Whether it can have a window more. What is a part of something else can't.
    pub is_whole: bool,
    /// Whether a window shows it.
    pub is_open: bool,
}

impl Entry {
    fn of(section: &'static Section, cx: &App) -> Self {
        Self {
            key: section.id.into(),
            name: section.name.into(),
            about: section.about.into(),
            icon: section.icon,
            waiting: Badges::of(section.id, cx),
            create: section.create.map(|create| (section.id, create)),
            is_whole: section.within.is_none(),
            is_open: own_section(section.id, cx),
        }
    }
}

/// Everything, in the order of the features, then what the AI made, and the settings last.
pub fn all(cx: &mut App) -> Vec<Entry> {
    let mut all: Vec<Entry> = listed(cx).map(|section| Entry::of(section, cx)).collect();
    for screen in Screens::all(cx).read(cx).list() {
        let key = SharedString::from(format!("{SCREEN}:{}", screen.id));
        all.push(Entry {
            name: screen.name.clone().into(),
            about: screen.about.clone().into(),
            icon: hub_screens_ui::icon(&screen.icon),
            waiting: 0,
            create: None,
            is_whole: true,
            is_open: own_section(&key, cx),
            key,
        });
    }
    all.push(Entry {
        key: SETTINGS.into(),
        name: "Settings".into(),
        about: "Appearance, notifications, AI and your hub".into(),
        icon: Icon::Settings,
        waiting: 0,
        create: None,
        is_whole: false,
        is_open: own_section(SETTINGS, cx),
    });
    all
}

/// The ones in the dock, in their order.
pub fn pinned(cx: &mut App) -> Vec<Entry> {
    let mut all = all(cx);
    let keys = Dock::of(cx).read(cx).keys();
    let take = |key: &String| Some(all.swap_remove(all.iter().position(|entry| entry.key == key.as_str())?));
    keys.iter().filter_map(take).collect()
}

/// What this person has pinned.
pub struct Dock {
    pinned: Loaded<Pinned>,
}

impl Dock {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            Loaded::follow(
                cx,
                &["dock"],
                |this: &mut Self| &mut this.pinned,
                |session| async move { session.dock().await },
            );
            Self { pinned: Loaded::Loading }
        })
    }

    /// Whether it is known what is in it, or at least that nobody will say.
    pub fn is_here(&self) -> bool {
        !matches!(self.pinned, Loaded::Loading)
    }

    /// The keys of what is pinned. Something in it may be gone since then.
    fn keys(&self) -> Vec<String> {
        let chosen = self.pinned.ready().and_then(|pinned| pinned.places.clone());
        chosen.unwrap_or_else(|| AT_FIRST.iter().map(|&key| key.to_owned()).collect())
    }

    pub fn has(&self, key: &str) -> bool {
        self.keys().iter().any(|pinned| pinned == key)
    }

    /// Puts something at the end of the dock, or takes it out.
    pub fn pin(&mut self, key: &str, is_pinned: bool, cx: &mut Context<Self>) {
        let mut keys = self.keys();
        keys.retain(|pinned| pinned != key);
        if is_pinned {
            keys.push(key.to_owned());
        }
        self.change(keys, cx);
    }

    /// Puts something that is already in the dock, or not yet, to where `before` is.
    pub fn place(&mut self, key: &str, before: &str, cx: &mut Context<Self>) {
        if key == before {
            return;
        }
        let mut keys = self.keys();
        let from = keys.iter().position(|pinned| pinned == key);
        let Some(to) = keys.iter().position(|pinned| pinned == before) else { return };
        if let Some(from) = from {
            keys.remove(from);
        }
        // Everything between has moved up if it came from before, so that it lands where the pointer is either way.
        keys.insert(to.min(keys.len()), key.to_owned());
        self.change(keys, cx);
    }

    fn change(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        let before = self.pinned.ready().cloned().unwrap_or_default();
        let after = Pinned { places: Some(keys) };
        if before == after {
            return;
        }
        // It is there at once, and the hub hears of it.
        self.pinned = Loaded::Ready(after.clone());
        cx.notify();
        let session = Account::session(cx);
        let kept = online(cx, async move { session.keep_dock(&after).await });
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            let _ = this.update(cx, |this, cx| match kept {
                Ok(()) => can_undo(move |session| async move { session.keep_dock(&before).await }, cx),
                Err(error) => {
                    this.pinned = Loaded::Ready(before);
                    cx.notify();
                    did_not_work("Couldn't change what is pinned to Home.", &error, cx);
                }
            });
        })
        .detach();
    }
}
