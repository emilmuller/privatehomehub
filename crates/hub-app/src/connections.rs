//! What the hub is connected with, on one page in the settings, whichever part of the app knows how.
//!
//! Every kind of connection has a [`Connected`] of its own: the accounts, the connectors, the plugins, the apps. The page
//! shows them below each other. What they can add stands together in "Add connection", as a [`ToConnect`] each, so that
//! nobody has to know which kind of connection a service is.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, Context, Entity, EntityId, Pixels, SharedString, Subscription, Window, div};
use hub_client::protocol::Audience;
use hub_ui::{ActiveStyle, Icon};
use hub_views::called::{Fit, Typed};

use crate::{seen_by, seen_by_icon};

/// Something that somebody can connect the hub with.
#[derive(Clone)]
pub struct ToConnect {
    /// Never shown. No other one has the same.
    pub key: SharedString,
    pub name: SharedString,
    /// What it brings, in a line.
    pub about: SharedString,
    /// The heading that it stands under, with others like it.
    pub kind: &'static str,
    pub is_for: IsFor,
    pub sign: DrawSign,
    /// Asks for what it takes, in a dialog.
    pub connect: Rc<dyn Fn(&mut Window, &mut App)>,
}

/// Draws a sign as large as this.
pub type DrawSign = Rc<dyn Fn(Pixels, &App) -> AnyElement>;

/// An icon on a plate, as large as the tiles of the services beside it.
pub fn sign_on_plate(sign: impl Fn(Pixels, &App) -> AnyElement + 'static) -> DrawSign {
    Rc::new(move |size, cx| {
        let plate = div().flex().flex_none().items_center().justify_center().size(size).rounded(size * 0.26);
        plate.bg(cx.style().colors.subtle_hover).child(sign(size * 0.56, cx)).into_any_element()
    })
}

/// The same for an icon, which is as dark as the name beside it.
pub fn icon_on_plate(icon: Icon) -> DrawSign {
    sign_on_plate(move |size, cx| icon.size(size).text_color(cx.style().colors.text).into_any_element())
}

/// Who has something from a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsFor {
    /// It is always for them.
    Always(Audience),
    /// Somebody chooses on the way. This says what, such as “You choose who can use it”.
    Chosen(&'static str),
}

impl IsFor {
    pub fn icon(self) -> Icon {
        match self {
            Self::Always(audience) => seen_by_icon(audience),
            Self::Chosen(_) => Icon::Shield,
        }
    }

    pub fn words(self, cx: &App) -> SharedString {
        match self {
            Self::Always(audience) => seen_by(audience, cx),
            Self::Chosen(what) => what.into(),
        }
    }
}

impl ToConnect {
    /// How well it fits what somebody typed. What it is for comes after its name. The best is the least.
    pub fn fits(&self, typed: &Typed) -> Option<(bool, Fit)> {
        let by_name = typed.fits(&self.name, "").map(|fit| (false, fit));
        let all = || typed.fits(&format!("{} {} {}", self.name, self.about, self.kind), "");
        by_name.or_else(|| Some((true, all()?)))
    }
}

/// One kind of connection: the ones that are there, as a part of the page, and what can be added.
pub trait Connected: Render + Sized + 'static {
    /// Whether there are none. `None` until the hub has said.
    fn is_empty(&self) -> Option<bool>;

    /// Everything of this kind that somebody can add.
    fn to_connect(&self, cx: &App) -> Vec<ToConnect>;

    /// What else these words lead to, such as the address of a website. They are as somebody typed them.
    fn understands(&self, _words: &str, _cx: &App) -> Vec<(Meant, ToConnect)> {
        Vec::new()
    }
}

/// How sure it is that somebody means this with what they typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meant {
    /// It can't be anything else.
    Surely,
    /// It is there for when nothing else is what they look for.
    Otherwise,
}

/// What somebody can add who typed something.
#[derive(Default)]
pub struct Suits {
    /// It can't be anything else, so nobody has to look any further, least of all on the internet.
    pub meant: Vec<ToConnect>,
    /// Those with such a name, the best first.
    pub named: Vec<ToConnect>,
    /// For when nothing else is what they look for.
    pub otherwise: Vec<ToConnect>,
}

/// Any [`Connected`].
#[derive(Clone)]
pub struct AnyConnected {
    pub view: AnyView,
    is_empty: Rc<dyn Fn(&App) -> Option<bool>>,
    to_connect: Rc<dyn Fn(&App) -> Vec<ToConnect>>,
    understands: Rc<dyn Fn(&str, &App) -> Vec<(Meant, ToConnect)>>,
    follow: Rc<dyn Fn(EntityId, &mut App) -> Subscription>,
}

impl<T: Connected> From<Entity<T>> for AnyConnected {
    fn from(one: Entity<T>) -> Self {
        let (empty, all, words, news) = (one.clone(), one.clone(), one.clone(), one.clone());
        Self {
            view: one.into(),
            is_empty: Rc::new(move |cx| empty.read(cx).is_empty()),
            to_connect: Rc::new(move |cx| all.read(cx).to_connect(cx)),
            understands: Rc::new(move |typed, cx| words.read(cx).understands(typed, cx)),
            follow: Rc::new(move |page, cx| cx.observe(&news, move |_, cx| cx.notify(page))),
        }
    }
}

impl AnyConnected {
    pub fn is_empty(&self, cx: &App) -> Option<bool> {
        (self.is_empty)(cx)
    }

    pub fn to_connect(&self, cx: &App) -> Vec<ToConnect> {
        (self.to_connect)(cx)
    }

    /// Draws a page again whenever something changes here.
    pub fn follow<P: 'static>(&self, cx: &mut Context<P>) {
        let page = cx.entity_id();
        (self.follow)(page, cx).detach();
    }

    pub fn suits(all: &[Self], typed: &str, cx: &App) -> Suits {
        let words = Typed::new(typed);
        let named = all.iter().flat_map(|one| one.to_connect(cx));
        let mut named: Vec<_> = named.filter_map(|one| Some((one.fits(&words)?, one))).collect();
        named.sort_by_key(|(how_well, _)| *how_well);
        let named = named.into_iter().map(|(_, one)| one).collect();
        let understood = all.iter().flat_map(|one| (one.understands)(typed, cx));
        let (meant, otherwise): (Vec<_>, Vec<_>) = understood.partition(|(meant, _)| *meant == Meant::Surely);
        let only = |found: Vec<(Meant, ToConnect)>| found.into_iter().map(|(_, one)| one).collect();
        Suits { meant: only(meant), named, otherwise: only(otherwise) }
    }
}
