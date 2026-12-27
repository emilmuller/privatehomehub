//! A page that the app brings along, the way this home wants it: under the name it has here, with what programs add
//! beside it, or with another page in its place.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Empty, Entity, Window};
use hub_app::{InTab, Section, Thing, on_arrangement, shown_in};
use hub_elements_ui::{Additions, Screens, additions};
use hub_ui::Arranged;

use crate::ScreenPage;

/// The whole page of a section, for a window or a tab.
pub fn section_thing(section: &Section, cx: &App) -> Thing {
    let section = *section;
    let thing = section.thing_at(section.id, move |window, cx| cx.new(|cx| OurPage::new(section, window, cx)));
    let mut thing = thing.arranged(|page, cx| {
        let page = page.clone().downcast::<OurPage>().ok()?;
        Some(page.read(cx).arranged.clone())
    });
    (thing.title, thing.sign) = (section.name_here(cx), section.icon_here(cx).into());
    thing
}

struct OurPage {
    section: Section,
    /// It is made when somebody first has to see it.
    ours: Option<AnyView>,
    instead: Option<Entity<ScreenPage>>,
    beside: Entity<Additions>,
    arranged: Entity<Arranged>,
}

impl OurPage {
    fn new(section: Section, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let screens = Screens::all(cx);
        cx.observe_in(&screens, window, |this, _, window, cx| this.look(window, cx)).detach();
        on_arrangement(cx, Self::arrange);
        let beside = additions(section.id, None, None, cx);
        cx.observe(&beside, |this, _, cx| this.arrange(cx)).detach();
        let arranged = cx.new(|_| Arranged::new(section.name));
        let mut this = Self { section, ours: None, instead: None, beside, arranged };
        this.look(window, cx);
        this
    }

    /// The page that stands in for ours, as long as it works.
    fn stand_in(&self, cx: &App) -> Option<&Entity<ScreenPage>> {
        self.instead.as_ref().filter(|page| !page.read(cx).is_broken(cx))
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = Screens::all(cx).read(cx).instead_of(self.section.id).cloned();
        let now = self.instead.as_ref().map(|page| page.read(cx).screen.id);
        if wanted.as_ref().map(|screen| screen.id) != now {
            self.instead = wanted.map(|screen| {
                let id = screen.id;
                let page = cx.new(|cx| ScreenPage::new(screen, id, cx));
                cx.observe_in(&page, window, |this, _, window, cx| this.look(window, cx)).detach();
                page
            });
        }
        if self.stand_in(cx).is_none() && self.ours.is_none() {
            self.ours = Some((self.section.open)(window, cx));
        }
        self.arrange(cx);
    }

    /// Tells the parts of the page what is different about it here.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let stand_in = self.stand_in(cx).map(|page| page.read(cx).screen.name.clone());
        let has_beside = stand_in.is_none() && !self.beside.read(cx).is_empty(cx);
        let beside = has_beside.then(|| self.beside.clone().into());
        let usual = stand_in.map_or(self.section.name.into(), Into::into);
        let name = self.section.name_here(cx);
        self.arranged.update(cx, |arranged, cx| arranged.change(usual, name, beside, cx));
        cx.notify();
    }
}

impl Render for OurPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, name) = (self.section.id, self.section.name_here(cx));
        // What it shows can have a name of its own, such as that of a folder.
        if shown_in(window.window_handle().window_id(), cx).is_some_and(|key| key == id) {
            InTab::here(window, cx).shows(id, name.clone(), self.section.icon_here(cx), window, cx);
        }
        if let Some(page) = self.stand_in(cx) {
            return page.clone().into_any_element();
        }
        self.ours.clone().map_or_else(|| Empty.into_any_element(), |ours| self.section.signed(ours))
    }
}
