//! Draws the screens that the AI makes.
//!
//! The hub says what is to be seen, as [`Part`](hub_client::protocol::screens::Part)s, and this crate gives it the look
//! of the rest of the app. So nothing the AI makes can look out of place.
//!
//! - [`Screens`] knows which ones there are, and [`page`] keeps the ones people have opened.
//! - `page` is one of them: what it remembers, and what happens when somebody presses something.
//! - `draw`, `items`, `chart` and `form` draw the parts.

mod chart;
mod draw;
mod form;
mod items;
mod page;
mod paint;

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, Window};
use hub_app::{Loaded, keep, keep_in, on_any_change};
use hub_client::protocol::screens::{Glances, Screen};
use hub_ui::Icon;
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

/// The screens that people opened in a window. Each is still as somebody left it when they come back to it.
#[derive(Default)]
struct Pages(HashMap<Uuid, Entity<ScreenPage>>);

/// The page of one of them, for this window. Empty if there is no such screen.
pub fn page(id: Uuid, window: &mut Window, cx: &mut App) -> AnyView {
    let pages = keep_in(window, cx, |_, _| Pages::default());
    if let Some(page) = pages.read(cx).0.get(&id) {
        return page.clone().into();
    }
    let screens = Screens::all(cx);
    let Some(screen) = screens.read(cx).list().iter().find(|screen| screen.id == id).cloned() else {
        return cx.new(|_| gpui_kit::Empty).into();
    };
    let page = cx.new(|cx| ScreenPage::new(screen, cx));
    pages.update(cx, |pages, _| pages.0.insert(id, page.clone()));
    page.into()
}

/// The icon of a screen, or one that goes with anything.
pub fn icon(name: &str) -> Icon {
    Icon::named(name).unwrap_or(Icon::Named("layout-grid"))
}
