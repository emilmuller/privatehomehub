use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyView, App, Context, Entity, EventEmitter, StyleRefinement, Window, div, px};
use hub_app::{Account, Badges, Destination, HubIs, Section};
use hub_ui::{
    Backdrop, Icon, Light, NavItem, Navigation, Picked, Profile, TitleBar, logo, menu,
    motion::{ARRIVE, Rise},
    nav_is_narrow, nav_width,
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
    hub_messages_ui::MESSAGES,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_files_ui::PHOTOS,
    hub_files_ui::FILES,
    pages::PEOPLE,
    // Under Settings.
    pages::YOUR_HOME,
    pages::DEVICES,
    hub_apps_ui::CONNECTED_APPS,
    hub_files_ui::BACKUPS,
    pages::RESTORE_POINTS,
];

/// The inside of the hub: places to go on the left, and the one you are at on the right.
pub struct Shell {
    section: &'static Section,
    /// Where to go back to from the settings.
    before: &'static Section,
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
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        // Without the hub, nobody is home.
        cx.observe_global::<HubIs>(|this, cx| {
            let there = *cx.global::<HubIs>() == HubIs::There;
            this.backdrop.update(cx, |backdrop, cx| backdrop.turn_lights(there, cx));
            cx.notify();
        })
        .detach();
        for section in SECTIONS {
            if let Some(start) = section.start.filter(|_| section.is_for_me(cx)) {
                start(cx);
            }
        }
        let first = &SECTIONS[0];
        let page = (first.open)(window, cx);
        Self { section: first, before: first, page, visit: 0, backdrop, people: remember::people() }
    }

    fn open(&mut self, section: &'static Section, window: &mut Window, cx: &mut Context<Self>) {
        if !self.section.setting {
            self.before = self.section;
        }
        self.section = section;
        self.page = (section.open)(window, cx);
        self.visit += 1;
        // The house is what Home is about. Everywhere else it stays in the background.
        self.backdrop.update(cx, |backdrop, cx| backdrop.focus(section.id == pages::HOME.id, cx));
        cx.notify();
    }

    fn navigation(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = nav_is_narrow(window);
        let settings = self.section.setting;
        let items: Vec<NavItem> = SECTIONS
            .iter()
            .filter(|section| section.setting == settings && section.is_for_me(cx))
            .map(|section| {
                let go = cx.listener(move |this, _, window, cx| this.open(section, window, cx));
                NavItem::new(section.id, section.icon, section.name, go)
                    .selected(self.section.id == section.id)
                    .badge(Badges::of(section.id, cx))
            })
            .collect();
        // The settings take the place of everything else until somebody goes back.
        let list = if settings {
            let back = cx.listener(|this, _, window, cx| this.open(this.before, window, cx));
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(NavItem::new("back", Icon::Back, if narrow { "Back" } else { "Settings" }, back))
                .child(Navigation::new(items))
        } else {
            div().child(Navigation::new(items))
        };
        let first_setting = SECTIONS.iter().find(|section| section.setting && section.is_for_me(cx));
        let settings = first_setting.filter(|_| !settings).map(|section| {
            let open = cx.listener(move |this, _, window, cx| this.open(section, window, cx));
            NavItem::new("settings", Icon::Settings, "Settings", open)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(nav_width(window, cx))
            .h_full()
            .px(px(12.))
            .pt(px(12.))
            .pb(px(14.))
            .child(list.rise(("list", usize::from(self.section.setting)), 0))
            .child(div().flex_1())
            .children(settings)
            .child(div().h(px(6.)))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = cx.global::<Account>().me.hub.name.clone();
        let looking = (*cx.global::<HubIs>() == HubIs::Away).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(Light::new("looking", px(10.)).working(true))
                .child("Your hub does not answer. Looking for it.")
                .rise("looking", 0)
        });
        // Home is only drawn again when something on it changes, and not for every flake of snow behind it. The other
        // pages have nothing that moves behind them. That is as far as this may go: gpui forgets where the buttons of
        // the window are when it keeps what it drew, and Windows asks for them.
        let page = if self.section.id == pages::HOME.id {
            self.page.clone().cached(StyleRefinement::default().size_full()).into_any_element()
        } else {
            self.page.clone().into_any_element()
        };
        let page = div().size_full().child(page).rise(("page", self.visit), 0);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(TitleBar::new().child(logo(px(16.))).child(hub).children(looking))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.navigation(window, cx))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(page)),
            )
            .rise_for(ARRIVE, 0., "inside", 0)
    }
}
