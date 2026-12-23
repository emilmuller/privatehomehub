use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyView, App, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle, MouseButton, NavigationDirection,
    SharedString, StyleRefinement, Window, div, px,
};
use hub_app::{Account, Badges, HubIs, Section};
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Backdrop, Icon, Kind, Picked, Platform, Profile, Rail, RailItem, Torn, menu,
    motion::{ARRIVE, Rise},
    open_menu, set_rail,
};
use uuid::Uuid;

use crate::{
    commands::{self, keys},
    desk,
    desktop::Going,
    pages,
    remember::{self, Person},
    share,
};

/// Everything there is to see, in the order of the strip on the left. A new feature adds its section here.
pub static SECTIONS: &[Section] = &[
    pages::HOME,
    hub_messages_ui::MESSAGES,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_files_ui::PHOTOS,
    hub_files_ui::FILES,
    pages::PEOPLE,
    // In the window with the settings.
    pages::YOUR_HOME,
    pages::DEVICES,
    hub_apps_ui::CONNECTED_APPS,
    hub_files_ui::BACKUPS,
    pages::RESTORE_POINTS,
];

/// The sections that stand in the strip on the left, for whoever is signed in.
pub fn places(cx: &App) -> Vec<&'static Section> {
    SECTIONS.iter().filter(|section| !section.setting && section.is_for_me(cx)).collect()
}

/// Something that a window can show.
#[derive(Clone, Copy)]
pub enum Place {
    Section(&'static Section),
    /// A screen that the AI made.
    Screen(Uuid),
}

impl Place {
    /// The name of its own window.
    pub fn key(self) -> SharedString {
        match self {
            Self::Section(section) => section.id.into(),
            Self::Screen(id) => format!("screen:{id}").into(),
        }
    }

    fn is(self, id: &str) -> bool {
        matches!(self, Self::Section(section) if section.id == id)
    }

    fn name(self, cx: &mut App) -> SharedString {
        match self {
            Self::Section(section) => section.name.into(),
            Self::Screen(id) => {
                let screens = Screens::all(cx);
                let list = screens.read(cx).list();
                list.iter().find(|screen| screen.id == id).map_or("".into(), |screen| screen.name.clone().into())
            }
        }
    }

    /// Makes the page of it, or finds the one this window had before.
    pub fn page(self, window: &mut Window, cx: &mut App) -> AnyView {
        match self {
            Self::Section(section) => (section.open)(window, cx),
            Self::Screen(id) => hub_screens_ui::page(id, window, cx),
        }
    }
}

/// The inside of the hub: a strip with the places to go, and the one you are at next to it.
pub struct Shell {
    place: Place,
    page: AnyView,
    /// Where somebody was before, and where they came back from.
    before: Vec<Place>,
    after: Vec<Place>,
    /// Counts the pages, so that each one moves into view.
    visit: usize,
    backdrop: Entity<Backdrop>,
    screens: Entity<Screens>,
    /// A screen somebody asked for that has not arrived yet, because the AI made it only just now.
    awaited: Option<Uuid>,
    /// Everybody who uses this computer.
    people: Vec<Person>,
    here: FocusHandle,
}

impl EventEmitter<Going> for Shell {}

impl Shell {
    pub fn new(place: Place, backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        set_rail(cx.style().metrics.rail_width, window, cx);
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        // Without the hub, nobody is home.
        cx.observe_global::<HubIs>(|this, cx| {
            let there = *cx.global::<HubIs>() == HubIs::There;
            this.backdrop.update(cx, |backdrop, cx| backdrop.turn_lights(there, cx));
            cx.notify();
        })
        .detach();
        let screens = Screens::all(cx);
        cx.observe_in(&screens, window, |this, screens, window, cx| {
            let there = |id: Uuid, cx: &Context<Self>| screens.read(cx).list().iter().any(|screen| screen.id == id);
            if let Some(id) = this.awaited.filter(|id| there(*id, cx)) {
                this.open(Place::Screen(id), window, cx);
            }
            // Somebody removed it.
            if matches!(this.place, Place::Screen(id) if !there(id, cx)) {
                this.open(desk::first_place(), window, cx);
            }
            cx.notify();
        })
        .detach();
        let here = cx.focus_handle();
        window.focus(&here, cx);
        let page = place.page(window, cx);
        backdrop.update(cx, |backdrop, cx| backdrop.focus(place.is(pages::HOME.id), cx));
        let this = Self {
            place,
            page,
            before: Vec::new(),
            after: Vec::new(),
            visit: 0,
            backdrop,
            screens,
            awaited: None,
            people: remember::people(),
            here,
        };
        this.name_window(window, cx);
        this
    }

    pub fn place(&self) -> Place {
        self.place
    }

    /// What the taskbar and Alt+Tab call it.
    fn name_window(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, hub) = (self.place.name(cx), cx.global::<Account>().me.hub.name.clone());
        window.set_window_title(&format!("{name} \u{2013} {hub}"));
    }

    pub fn open(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if place.key() == self.place.key() {
            return;
        }
        let from = self.place;
        if self.show(place, window, cx) {
            self.before.push(from);
            self.after.clear();
        }
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.place;
        if let Some(place) = self.before.pop()
            && self.show(place, window, cx)
        {
            self.after.push(from);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.place;
        if let Some(place) = self.after.pop()
            && self.show(place, window, cx)
        {
            self.before.push(from);
        }
    }

    fn show(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.awaited = None;
        if let Place::Screen(id) = place
            && !self.screens.read(cx).list().iter().any(|screen| screen.id == id)
        {
            self.awaited = Some(id);
            return false;
        }
        // The page may take it from here.
        window.focus(&self.here, cx);
        self.page = place.page(window, cx);
        self.place = place;
        self.visit += 1;
        // The house is what Home is about. Everywhere else it is only the light that comes in.
        self.backdrop.update(cx, |backdrop, cx| backdrop.focus(place.is(pages::HOME.id), cx));
        self.name_window(window, cx);
        cx.notify();
        true
    }

    fn item(&self, place: Place, icon: Icon, name: SharedString, badge: usize, cx: &mut Context<Self>) -> RailItem {
        let go = cx.listener(move |this, _, window, cx| this.open(place, window, cx));
        RailItem::new(SharedString::from(format!("place-{}", place.key())), icon, name, go)
            .selected(place.key() == self.place.key())
            .badge(badge)
            .on_apart(move |window, cx| {
                // Pulled out of the window it appears where it was let go.
                let pointer = window.mouse_position();
                let size = window.viewport_size();
                let outside = pointer.x < px(0.) || pointer.y < px(0.) || pointer.x > size.width || pointer.y > size.height;
                let at = outside.then(|| window.bounds().origin + pointer);
                cx.defer(move |cx| desk::open_apart(place, at, cx));
            })
            .on_menu(move |at, window, cx| {
                let create = match place {
                    Place::Section(section) => section.create,
                    Place::Screen(_) => None,
                };
                let mut options = vec![Picked::from("Open in its own window").icon(Icon::Window)];
                options.extend(create.map(|create| Picked::from(create.name).icon(Icon::Add).divided()));
                open_menu(
                    at,
                    options,
                    move |index, _, cx| match (index, place, create) {
                        (1, Place::Section(section), Some(create)) => {
                            hub_app::go_to_and(section.id, move |window, cx| (create.make)(window, cx), cx);
                        }
                        _ => desk::open_apart(place, None, cx),
                    },
                    window,
                    cx,
                );
            })
    }

    /// The places to go, what the AI made, and at the bottom who is here.
    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let mut items = Vec::new();
        for section in places(cx) {
            let badge = Badges::of(section.id, cx);
            items.push(self.item(Place::Section(section), section.icon, section.name.into(), badge, cx));
        }
        let made: Vec<_> = self.screens.read(cx).list().to_vec();
        let made: Vec<_> = made
            .into_iter()
            .map(|screen| {
                let icon = hub_screens_ui::icon(&screen.icon);
                self.item(Place::Screen(screen.id), icon, screen.name.into(), 0, cx)
            })
            .collect();
        let made = (!made.is_empty()).then(|| {
            div()
                .child(div().h(px(1.)).mx(px(14.)).my(px(8.)).bg(c.divider))
                .child(Rail::new(made))
        });
        let mac = style.platform == Platform::MacOs;
        let settings = RailItem::new("settings", Icon::Settings, "Settings", |_, _, cx| desk::open_settings(None, cx));
        let is_home = self.place.is(pages::HOME.id);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(style.metrics.rail_width)
            .h_full()
            .px(px(5.))
            .pb(px(6.))
            .border_r_1()
            .border_color(c.divider)
            .bg(if is_home { c.mist } else { c.mist.opacity(0.35) })
            .child(if mac { div().h(style.metrics.title_bar_height).into_any_element() } else { self.app_menu(cx) })
            .child(
                div()
                    .id("places")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(Rail::new(items))
                    .children(made),
            )
            .child(settings)
            .child(self.profile(cx))
    }

    /// What concerns the whole app. A Mac has a menu for that at the top of the screen.
    fn app_menu(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let place = self.place;
        let options = vec![
            Picked::from("New window").icon(Icon::Window).keys(keys("Ctrl+Shift+N")),
            Picked::from("Move this to its own window").icon(Icon::Apart).keys(keys("Ctrl+Shift+O")),
            Picked::from("Search everything").icon(Icon::Search).keys(keys("Ctrl+K")).divided(),
            Picked::from("Settings").icon(Icon::Settings).keys(keys("Ctrl+,")),
            Picked::from("Close the app").icon(Icon::Power).divided(),
        ];
        let button = hub_ui::Button::icon_logo("app-menu", "Menu").kind(Kind::Subtle);
        let menu = menu("app-menu-list", button, Anchor::TopLeft, options, move |index, _, cx| match index {
            0 => desk::open_main(Some(place), None, cx),
            1 => desk::open_apart(place, None, cx),
            2 => crate::search::open(cx),
            3 => desk::open_settings(None, cx),
            _ => commands::quit(cx),
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(cx.style().metrics.title_bar_height)
            .child(menu)
            .into_any_element()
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
        let me = Profile::new("me", me.person.name);
        menu("profile", me, Anchor::BottomLeft, options, pick).trigger_style(StyleRefinement::default().w_full())
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div().size_full().child(self.page.clone()).rise_for(
            hub_ui::motion::PAGE,
            0.,
            ("page", self.visit),
            0,
        );
        div()
            .id("shell")
            .flex()
            .size_full()
            .track_focus(&self.here)
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.go_back(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| this.go_forward(window, cx)),
            )
            // Pulled out of the window, a place gets a window of its own.
            .on_drag_move(|event: &DragMoveEvent<Torn>, window, cx| {
                let (at, size) = (event.event.position, window.viewport_size());
                let away = px(14.);
                if at.x < -away || at.y < -away || at.x > size.width + away || at.y > size.height + away {
                    let open = event.drag(cx).open.clone();
                    cx.stop_active_drag(window);
                    open(window, cx);
                }
            })
            .child(self.rail(cx))
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(page))
            .rise_for(ARRIVE, 0., "inside", 0)
    }
}
