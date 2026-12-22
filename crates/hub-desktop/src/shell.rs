use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyView, App, Context, Entity, EventEmitter, StyleRefinement, Window, div, px};
use hub_app::{Account, Destination, Section};
use hub_ui::{
    ActiveStyle, Backdrop, Icon, MenuItem, NavItem, Navigation, Profile, TitleBar, logo, menu,
    motion::{ARRIVE, Rise},
};

use crate::{
    desktop::Going,
    pages,
    remember::{self, Person},
    share,
};

/// Everything there is to see, in the order of the list on the left. A new feature adds its section here.
pub const SECTIONS: &[Section] = &[
    pages::HOME,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_files_ui::PHOTOS,
    pages::PEOPLE,
    pages::DEVICES,
    hub_apps_ui::CONNECTED_APPS,
    pages::RESTORE_POINTS,
];

/// The inside of the hub: places to go on the left, and the one you are at on the right.
pub struct Shell {
    section: &'static str,
    page: AnyView,
    /// Counts the pages, so that each one moves into view.
    visit: usize,
    backdrop: Entity<Backdrop>,
    /// Everybody who uses this computer.
    people: Vec<Person>,
}

impl EventEmitter<Going> for Shell {}

impl Shell {
    pub fn new(backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_global_in::<Destination>(window, |this, window, cx| {
            let wanted = std::mem::take(&mut cx.global_mut::<Destination>().0);
            if let Some(section) = wanted.and_then(|id| SECTIONS.iter().find(|section| section.id == id)) {
                this.open(section, window, cx);
            }
        })
        .detach();
        let first = &SECTIONS[0];
        Self { section: first.id, page: (first.open)(window, cx), visit: 0, backdrop, people: remember::people() }
    }

    fn open(&mut self, section: &Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section.id;
        self.page = (section.open)(window, cx);
        self.visit += 1;
        // The house is what Home is about. Everywhere else it stays in the background.
        self.backdrop.update(cx, |backdrop, cx| backdrop.focus(section.id == pages::HOME.id, cx));
        cx.notify();
    }

    fn navigation(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let items: Vec<NavItem> = SECTIONS
            .iter()
            .filter(|section| section.is_for_me(cx))
            .map(|section| {
                let go = cx.listener(move |this, _, window, cx| this.open(section, window, cx));
                NavItem::new(section.id, section.icon, section.name, go).selected(self.section == section.id)
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(style.metrics.nav_width)
            .h_full()
            .px(px(12.))
            .pt(px(12.))
            .pb(px(14.))
            .child(Navigation::new(items))
            .child(div().flex_1())
            .child(self.profile(cx))
    }

    /// Who is here, and everybody else who uses this computer.
    fn profile(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Account { session, me } = cx.global::<Account>().clone();
        let others: Vec<Person> =
            self.people.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
        let shell = cx.entity().downgrade();
        let go = |going: fn(&Person) -> Going, person: &Person| {
            let (shell, person) = (shell.clone(), person.clone());
            move |_: &mut Window, cx: &mut App| {
                let _ = shell.update(cx, |_, cx| cx.emit(going(&person)));
            }
        };
        let mut items: Vec<MenuItem> = others
            .iter()
            .map(|person| {
                let elsewhere = person.hub.key != session.hub().key();
                MenuItem::person(person.name.clone(), go(|person| Going::To(person.clone()), person))
                    .when(elsewhere, |item| item.note(person.hub.name.clone()))
            })
            .collect();
        let alone = others.is_empty();
        let somebody = {
            let shell = shell.clone();
            MenuItem::new(Icon::PersonAdd, "Somebody else", move |window, cx| {
                let shell = shell.clone();
                if alone {
                    share::ask(move |cx| drop(shell.update(cx, |_, cx| cx.emit(Going::ToSomebody))), window, cx);
                } else {
                    let _ = shell.update(cx, |_, cx| cx.emit(Going::ToSomebody));
                }
            })
        };
        items.push(somebody);
        let sign_out = MenuItem::new(Icon::SignOut, "Sign out", move |_, cx| {
            let _ = shell.update(cx, |_, cx| cx.emit(Going::Out));
        });
        items.push(sign_out.divided());
        let me = Profile::new("me", me.person.name, me.username);
        menu("profile", me, Anchor::BottomLeft, items).trigger_style(StyleRefinement::default().w_full())
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = cx.global::<Account>().me.hub.name.clone();
        let page = div().size_full().child(self.page.clone()).rise(("page", self.visit), 0);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(TitleBar::new().child(logo(px(16.))).child(hub))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.navigation(cx))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(page)),
            )
            .rise_for(ARRIVE, 0., "inside", 0)
    }
}
