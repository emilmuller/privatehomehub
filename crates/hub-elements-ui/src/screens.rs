//! Which programs a home has.

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{Loaded, keep, on_any_change};
use hub_client::protocol::{
    Audience,
    customize::page_of,
    screens::{Glance, Glances, Screen},
};
use uuid::Uuid;

/// What the keys of screens begin with, see [`hub_app::Thing::key`].
pub const SCREEN: &str = "screen";

/// Where people find what a program does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whereabouts {
    /// On a page of its own.
    Own(Uuid),
    /// On this page of ours, which it adds to or stands in for.
    Page(String),
    /// Nowhere, it works in the background.
    Background,
}

/// All programs this person has, kept up to date for as long as they are signed in.
pub struct Screens {
    list: Loaded<Vec<Screen>>,
    glances: Loaded<Glances>,
}

impl Screens {
    pub fn all(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx: &mut Context<Self>| {
            Loaded::follow(
                cx,
                &["screens"],
                |this: &mut Self| &mut this.list,
                |session| async move { session.screens().await },
            );
            let look =
                Loaded::fetcher(|this: &mut Self| &mut this.glances, |session| async move { session.glances().await });
            look(cx);
            on_any_change(cx, move |_, cx| {
                look(cx);
                Task::ready(())
            });
            Self { list: Loaded::Loading, glances: Loaded::Loading }
        })
    }

    /// Whether the hub has said by now which ones there are.
    pub fn is_known(&self) -> bool {
        self.list.ready().is_some()
    }

    /// The oldest first, so that they keep their places.
    pub fn list(&self) -> &[Screen] {
        self.list.ready().map_or(&[], Vec::as_slice)
    }

    /// Those that have a page of their own.
    pub fn pages(&self) -> impl Iterator<Item = &Screen> {
        self.list().iter().filter(|screen| screen.page && screen.replaces.is_none())
    }

    /// The elements that the AI has saved, for its answers and for all programs.
    pub fn elements(&self) -> impl Iterator<Item = &Screen> {
        self.list().iter().filter(|screen| screen.element.is_some())
    }

    /// Whether somebody removed it. As long as the hub has not said which ones there are, nobody knows.
    pub fn is_gone(&self, id: Uuid) -> bool {
        self.list.ready().is_some_and(|all| !all.iter().any(|screen| screen.has(id)))
    }

    pub fn get(&self, id: Uuid) -> Option<&Screen> {
        self.list().iter().find(|screen| screen.has(id))
    }

    /// Where to find this one. One that is not known yet is on its way, so it gets its own page.
    pub fn whereabouts(&self, id: Uuid) -> Whereabouts {
        self.get(id).map_or(Whereabouts::Own(id), whereabouts)
    }

    /// Where to find the one that people know by this name. One with a page of its own comes first.
    pub fn called(&self, name: &str) -> Option<Whereabouts> {
        let name = name.to_lowercase();
        let is_named = |screen: &&Screen| screen.element.is_none() && screen.name.to_lowercase() == name;
        let named = || self.list().iter().filter(is_named);
        named().find(|screen| screen.page && screen.replaces.is_none()).or_else(|| named().next()).map(whereabouts)
    }

    /// The one that stands in for a page of ours. What somebody has chosen for themselves comes first.
    pub fn instead_of(&self, page: &str) -> Option<&Screen> {
        let all = || self.list().iter().filter(|screen| screen.replaces.as_deref() == Some(page));
        let of = |wanted: fn(Audience) -> bool| all().find(|screen| wanted(screen.audience));
        of(|audience| audience == Audience::Private)
            .or_else(|| of(|audience| audience != Audience::Home))
            .or_else(|| all().next())
    }

    /// The programs that add something there.
    pub fn adding_to(&self, spot: &str) -> Vec<Uuid> {
        let adds = self.list().iter().flat_map(|screen| &screen.adds);
        adds.filter(|addition| addition.spot == spot).map(|addition| addition.from).collect()
    }

    /// The ones that have something to say on Home.
    pub fn glances(&self) -> Vec<(&Screen, &Glance)> {
        let Some(glances) = self.glances.ready() else { return vec![] };
        self.list().iter().filter_map(|screen| Some((screen, glances.get(&screen.id)?))).collect()
    }
}

fn whereabouts(screen: &Screen) -> Whereabouts {
    match (&screen.replaces, screen.page, screen.adds.first()) {
        (Some(page), _, _) => Whereabouts::Page(page.clone()),
        (None, true, _) => Whereabouts::Own(screen.id),
        (None, false, Some(addition)) => Whereabouts::Page(page_of(&addition.spot).to_owned()),
        (None, false, None) => Whereabouts::Background,
    }
}
