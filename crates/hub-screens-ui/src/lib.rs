//! Draws the screens that the AI makes.
//!
//! The hub says what is to be seen, as [`Part`](hub_client::protocol::screens::Part)s, and this crate gives it the look
//! of the rest of the app. So nothing the AI makes can look out of place.
//!
//! - [`Screens`] knows which ones there are, and [`thing`] shows one of them.
//! - `page` is one of them: what it remembers, and what happens when somebody presses something.
//! - `draw`, `items`, `chart` and `form` draw the parts.

mod chart;
mod draw;
mod form;
mod items;
mod page;
mod paint;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div};
use hub_app::{Loaded, Thing, close_tab, keep, now_showing, on_any_change};
use hub_client::protocol::screens::{Glances, Screen};
use hub_ui::{Icon, Toolbar, screen};
use uuid::Uuid;

pub use page::ScreenPage;

/// All screens this person has, kept up to date for as long as they are signed in.
pub struct Screens {
    list: Loaded<Vec<Screen>>,
    glances: Loaded<Glances>,
}

impl Screens {
    pub fn all(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            Loaded::follow(
                cx,
                &["screens"],
                |this: &mut Self| &mut this.list,
                |session| async move { session.screens().await },
            );
            let look = |cx: &mut Context<Self>| {
                let session = hub_app::Account::session(cx);
                Loaded::fetch(cx, |this: &mut Self| &mut this.glances, async move { session.glances().await });
            };
            look(cx);
            on_any_change(cx, move |_, cx| look(cx));
            Self { list: Loaded::Loading, glances: Loaded::Loading }
        })
    }

    /// The oldest first, so that they keep their places.
    pub fn list(&self) -> &[Screen] {
        self.list.ready().map_or(&[], Vec::as_slice)
    }

    pub fn get(&self, id: Uuid) -> Option<&Screen> {
        self.list().iter().find(|screen| screen.id == id)
    }

    /// The one that people know by this name.
    pub fn called(&self, name: &str) -> Option<&Screen> {
        self.list().iter().find(|screen| screen.name.to_lowercase() == name.to_lowercase())
    }

    /// The ones that have something to say on Home.
    pub fn glances(&self) -> Vec<(&Screen, &hub_client::protocol::screens::Glance)> {
        let Some(glances) = self.glances.ready() else { return vec![] };
        self.list().iter().filter_map(|screen| Some((screen, glances.get(&screen.id)?))).collect()
    }
}

/// What the keys of screens begin with, see [`Thing::key`].
pub const SCREEN: &str = "screen";

/// One of them, for a window or a tab. It may still be on its way, because the AI made it only just now.
pub fn thing(id: Uuid, cx: &mut App) -> Thing {
    let known = Screens::all(cx).read(cx).get(id).cloned();
    let (title, icon) = known.map_or(("Screen".into(), icon("")), |screen| name_of(&screen));
    Thing::new(format!("{SCREEN}:{id}"), title, icon, (720., 680.), move |window, cx| {
        cx.new(|cx| Shown::new(id, window, cx))
    })
}

fn name_of(screen: &Screen) -> (SharedString, Icon) {
    (screen.name.clone().into(), icon(&screen.icon))
}

/// A screen in a window, from the moment that it is there until somebody removes it.
struct Shown {
    id: Uuid,
    page: Option<Entity<ScreenPage>>,
}

impl Shown {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let screens = Screens::all(cx);
        cx.observe_in(&screens, window, |this, _, window, cx| this.look(window, cx)).detach();
        let mut this = Self { id, page: None };
        this.look(window, cx);
        this
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screens = Screens::all(cx);
        match screens.read(cx).get(self.id).cloned() {
            Some(screen) => {
                let (name, icon) = name_of(&screen);
                now_showing(format!("{SCREEN}:{}", self.id), name, icon, window, cx);
                if self.page.is_none() {
                    self.page = Some(cx.new(|cx| ScreenPage::new(screen, cx)));
                    cx.notify();
                }
            }
            None if self.page.is_some() => close_tab(window, cx),
            None => {}
        }
    }
}

impl Render for Shown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.page {
            Some(page) => page.clone().into_any_element(),
            None => screen(Toolbar::new(""), div(), cx).into_any_element(),
        }
    }
}

/// The icon of a screen, or one that goes with anything.
pub fn icon(name: &str) -> Icon {
    Icon::named(name).unwrap_or(Icon::Named("layout-grid"))
}
