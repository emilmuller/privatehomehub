//! The screens that the AI makes, in windows and tabs. What is on them is drawn by `hub-elements-ui`.
//!
//! - [`Screens`], which `hub-elements-ui` keeps, knows which ones there are, and [`thing`] shows one of them.
//! - `page` is one of them: its name, and what can be done with it.
//! - [`section_thing`] is a page of ours, with what this home has changed about it.

mod ours;
mod page;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div};
use hub_app::{InTab, Thing};
use hub_client::protocol::screens::Screen;
use hub_ui::{Icon, Toolbar, screen};
use uuid::Uuid;

pub use hub_elements_ui::{Brought, ProgramWidget, SCREEN, Screens, icon};
pub use ours::section_thing;
pub use page::ScreenPage;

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
    tab: InTab,
    page: Option<Entity<ScreenPage>>,
}

impl Shown {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let screens = Screens::all(cx);
        cx.observe_in(&screens, window, |this, _, window, cx| this.look(window, cx)).detach();
        let mut this = Self { id, tab: InTab::here(window, cx), page: None };
        this.look(window, cx);
        this
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screens = Screens::all(cx);
        match screens.read(cx).get(self.id).cloned() {
            Some(screen) => {
                let (name, icon) = name_of(&screen);
                self.tab.shows(format!("{SCREEN}:{}", self.id), name, icon, window, cx);
                if self.page.is_none() {
                    let id = self.id;
                    self.page = Some(cx.new(|cx| ScreenPage::new(screen, id, cx)));
                    cx.notify();
                }
            }
            None if self.page.is_some() => self.tab.close(window, cx),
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
