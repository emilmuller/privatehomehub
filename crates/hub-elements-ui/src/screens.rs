//! Which programs a home has.

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{Loaded, go_to_screen, keep, on_any_change};
use hub_client::protocol::screens::{Glance, Glances, Screen, Widget};
use hub_views::screens::{self, Whereabouts};
use serde_json::{Map, Value};
use uuid::Uuid;

/// What the keys of screens begin with, see [`hub_app::Thing::key`].
pub const SCREEN: &str = "screen";

/// All programs this person has, kept up to date for as long as they are signed in.
pub struct Screens {
    list: Loaded<Vec<Screen>>,
    glances: Loaded<Glances>,
    /// What somebody wants to see on a screen that is about to open.
    wanted: Option<(Uuid, Map<String, Value>)>,
}

/// The widgets for the desktop that programs bring. Kept up to date from the first time that somebody wants to know.
pub struct Brought {
    list: Loaded<Vec<Widget>>,
}

impl Brought {
    pub fn all(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx: &mut Context<Self>| {
            let look =
                Loaded::fetcher(|this: &mut Self| &mut this.list, |session| async move { session.widgets().await });
            look(cx);
            on_any_change(cx, move |_, cx| {
                look(cx);
                Task::ready(())
            });
            Self { list: Loaded::Loading }
        })
    }

    /// Whether the hub has said which ones there are.
    pub fn is_known(&self) -> bool {
        self.list.ready().is_some()
    }

    /// Those of a program are beside each other, in the order that it says.
    pub fn list(&self) -> &[Widget] {
        self.list.ready().map_or(&[], Vec::as_slice)
    }

    pub fn get(&self, screen: Uuid, id: &str) -> Option<&Widget> {
        self.list().iter().find(|widget| widget.screen == screen && widget.id == id)
    }

    /// The one that shows the same as the page of `half` does while it remembers this. That can be a list of another
    /// program at the same place, because one of them can show what all of them have.
    pub fn like(&self, screen: &Screen, half: Uuid, state: &Map<String, Value>) -> Option<&Widget> {
        let says = |value: &Value| !value.is_null() && value.as_str() != Some("");
        let asked = |widget: &Widget| widget.open.iter().filter(|(_, value)| says(value)).count();
        let is_like = |widget: &&Widget| {
            let is_same = |(name, value): (&String, &Value)| !says(value) || state.get(name) == Some(value);
            widget.open.iter().all(is_same)
                && if asked(widget) > 0 { screen.has(widget.screen) } else { widget.screen == half }
        };
        self.list().iter().filter(is_like).max_by_key(|widget| asked(widget))
    }
}

/// Opens a screen with this in mind from the start, such as which list somebody wants to see.
pub fn go_to_screen_at(id: Uuid, state: Map<String, Value>, cx: &mut App) {
    Screens::all(cx).update(cx, |screens, cx| {
        screens.wanted = Some((id, state));
        cx.notify();
    });
    go_to_screen(id, cx);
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
            Self { list: Loaded::Loading, glances: Loaded::Loading, wanted: None }
        })
    }

    /// Whether the hub has said by now which ones there are.
    pub fn is_known(&self) -> bool {
        self.list.ready().is_some()
    }

    /// What somebody wants to see on this one, see [`go_to_screen_at`]. It says so once.
    pub fn wanted(&mut self, screen: &Screen) -> Option<(Uuid, Map<String, Value>)> {
        self.wanted.take_if(|(id, _)| screen.has(*id))
    }

    /// The oldest first, so that they keep their places.
    pub fn list(&self) -> &[Screen] {
        self.list.ready().map_or(&[], Vec::as_slice)
    }

    /// Those that have a page of their own.
    pub fn pages(&self) -> impl Iterator<Item = &Screen> {
        screens::with_page(self.list())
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
        screens::whereabouts(self.list(), id)
    }

    /// Where to find the one that people know by this name. One with a page of its own comes first.
    pub fn called(&self, name: &str) -> Option<Whereabouts> {
        screens::called(self.list(), name)
    }

    /// The one that stands in for a page of ours. What somebody has chosen for themselves comes first.
    pub fn instead_of(&self, page: &str) -> Option<&Screen> {
        screens::instead_of(self.list(), page)
    }

    /// The programs that add something there.
    pub fn adding_to(&self, spot: &str) -> Vec<Uuid> {
        screens::adding_to(self.list(), spot)
    }

    /// The ones that have something to say on Home.
    pub fn glances(&self) -> Vec<(&Screen, &Glance)> {
        let Some(glances) = self.glances.ready() else { return vec![] };
        self.list().iter().filter_map(|screen| Some((screen, glances.get(&screen.id)?))).collect()
    }
}
