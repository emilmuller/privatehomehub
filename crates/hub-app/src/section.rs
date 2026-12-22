use std::collections::HashMap;

use gpui_kit::{AnyView, App, BorrowAppContext, Global, SharedString, Window};
use hub_client::protocol::Role;
use hub_ui::Icon;
use uuid::Uuid;

use crate::Account;

/// Makes something to look at. It is made anew at every visit. [`Account::session`] gives it the session.
type Open = fn(&mut Window, &mut App) -> AnyView;

/// A place to go in the app, such as the calendar. Every feature brings its own and the app lists them on the left.
///
/// ```ignore
/// pub const PHOTOS: Section =
///     Section::new("photos", "Photos", Icon::Photos, |window, cx| cx.new(|cx| Photos::new(window, cx)).into())
///         .glance(|_, cx| cx.new(NewestPhotos::new).into());
/// ```
#[derive(Clone, Copy)]
pub struct Section {
    /// For [`go_to`]. Never shown.
    pub id: &'static str,
    pub name: &'static str,
    pub icon: Icon,
    /// The page. It may use everything between the navigation and the edge of the window.
    pub open: Open,
    pub owner_only: bool,
    pub setting: bool,
    pub glance: Option<Open>,
    pub start: Option<fn(&mut App)>,
}

impl Section {
    pub const fn new(id: &'static str, name: &'static str, icon: Icon, open: Open) -> Self {
        Self { id, name, icon, open, owner_only: false, setting: false, glance: None, start: None }
    }

    /// Only for whoever runs the hub. The hub checks this too, so it only keeps the list tidy.
    pub const fn for_owners(mut self) -> Self {
        self.owner_only = true;
        self
    }

    /// Something to set up once and then forget about. It is listed under Settings.
    pub const fn setting(mut self) -> Self {
        self.setting = true;
        self
    }

    /// What Home shows of it, in a tile that leads here: the one thing somebody wants to know without opening it. There
    /// is room for about 240 by 80 pixels. Large words are `text_subtitle`, small ones `text_caption`.
    pub const fn glance(mut self, glance: Open) -> Self {
        self.glance = Some(glance);
        self
    }

    /// What it does as soon as somebody signs in, without being opened, such as reminding them of things. Something has
    /// to [`keep`](crate::keep) it, and it ends when they leave.
    pub const fn starts(mut self, start: fn(&mut App)) -> Self {
        self.start = Some(start);
        self
    }

    pub fn is_for_me(&self, cx: &App) -> bool {
        !self.owner_only || cx.global::<Account>().me.role == Role::Owner
    }
}

/// Where somebody can ask to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goal {
    /// By [`Section::id`].
    Section(&'static str),
    /// A screen that the AI made.
    Screen(Uuid),
    /// The same, by its name.
    ScreenCalled(SharedString),
}

/// Where somebody asked to go. The app watches it.
#[derive(Default)]
pub struct Destination(pub Option<Goal>);

impl Global for Destination {}

/// How many things wait in each section. The list on the left shows it.
#[derive(Default)]
pub struct Badges(HashMap<&'static str, usize>);

impl Global for Badges {}

impl Badges {
    pub fn of(section: &'static str, cx: &App) -> usize {
        cx.try_global::<Self>().and_then(|badges| badges.0.get(section).copied()).unwrap_or(0)
    }
}

/// Says how many things in a section somebody has not seen yet.
pub fn set_badge(section: &'static str, count: usize, cx: &mut App) {
    if Badges::of(section, cx) != count {
        cx.default_global::<Badges>().0.insert(section, count);
    }
}

/// Opens another section, from anywhere in the app.
pub fn go_to(section: &'static str, cx: &mut App) {
    cx.update_global::<Destination, _>(|destination, _| destination.0 = Some(Goal::Section(section)));
}

/// Opens a screen that the AI made.
pub fn go_to_screen(screen: Uuid, cx: &mut App) {
    cx.update_global::<Destination, _>(|destination, _| destination.0 = Some(Goal::Screen(screen)));
}

/// Opens a screen that the AI made and that people know by this name.
pub fn go_to_screen_called(name: SharedString, cx: &mut App) {
    cx.update_global::<Destination, _>(|destination, _| destination.0 = Some(Goal::ScreenCalled(name)));
}
