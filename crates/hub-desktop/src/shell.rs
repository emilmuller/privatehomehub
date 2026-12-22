use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyView, App, Context, Entity, EventEmitter, StyleRefinement, Window, div, px};
use hub_app::{Account, Destination, Section};
use hub_ui::{
    ActiveStyle, Backdrop, Icon, NavItem, Navigation, Picked, Profile, TitleBar, logo, menu,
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
    hub_files_ui::FILES,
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
            // Taking it is a change too, which leads here once more.
            if cx.global::<Destination>().0.is_none() {
                return;
            }
            let wanted = cx.global_mut::<Destination>().0.take();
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
        let mut options: Vec<Picked> = Vec::new();
        for person in &others {
            let elsewhere = person.hub.key != session.hub().key();
            let option = Picked::from(person.name.clone()).person();
            options.push(if elsewhere { option.note(person.hub.name.clone()) } else { option });
        }
        options.push(Picked::from("Somebody else").icon(Icon::PersonAdd));
        options.push(Picked::from("Sign out").icon(Icon::SignOut).divided());
        let shell = cx.entity().downgrade();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let shell = shell.clone();
            let go = move |going, cx: &mut App| drop(shell.update(cx, |_, cx| cx.emit(going)));
            if let Some(person) = others.get(index) {
                go(Going::To(person.clone()), cx);
            } else if index > others.len() {
                go(Going::Out, cx);
            } else if others.is_empty() {
                share::ask(move |cx| go(Going::ToSomebody, cx), window, cx);
            } else {
                go(Going::ToSomebody, cx);
            }
        };
        let me = Profile::new("me", me.person.name, me.username);
        menu("profile", me, Anchor::BottomLeft, options, pick).trigger_style(StyleRefinement::default().w_full())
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
