use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyView, App, ClickEvent, Context, Div, ElementId, Entity, EventEmitter, Pixels, SharedString,
    Window, canvas, div, px,
};
use hub_app::{
    Account, Badges, Create, HomeLocation, Loaded, Sign, Thing, all_doing, go_to, go_to_and, go_to_screen, on_doing,
    on_windows_change, open_window, own_section, show,
};
use hub_chat_ui::AtHand;
use hub_client::protocol::{PersonSummary, Role};
use hub_files_ui::{PhotoOfTheDay, choose_picture};
use hub_house_ui::{AtHome, HOUSE};
use hub_messages_ui::SharingPill;
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Backdrop, Busy, Button, Icon, Launcher, Light, Picked, Profile, StyledText, Tile, Toolbar, glance,
    glass, menu, motion::Rise, on_photo, open_menu, outlook,
};
use jiff::ZonedDateTime;

use crate::{
    commands::keys,
    desk,
    desktop::Going,
    locate,
    pages::{PEOPLE, TOPICS},
    remember::{self, Person},
    search,
    sections::{self, places},
    share,
};

/// Between the words and the edges.
const EDGE: Pixels = px(40.);
/// What a part of the sheet has around its words, to light up under the pointer.
const INNER: Pixels = px(12.);
/// The same in a narrow window, which has no room to give away.
const CLOSE: Pixels = px(20.);
/// Narrower than this, everything stands in one column, for a window at the edge of the screen.
const NARROW: Pixels = px(620.);
/// The least that something to open is wide.
const LEAST: Pixels = px(68.);

/// Where you start: a photo of yours with a welcome on it, and one sheet of glass with what is next, who wrote, what
/// there is to know, and all there is to open.
pub struct Home {
    backdrop: Entity<Backdrop>,
    photo: Entity<PhotoOfTheDay>,
    at_hand: Entity<AtHand>,
    glances: Vec<AnyView>,
    screens: Entity<Screens>,
    /// That others see where this person is right now, which should never be a surprise.
    sharing: Entity<SharingPill>,
    people: Loaded<Vec<PersonSummary>>,
    /// Everybody who uses this computer.
    known: Vec<Person>,
}

impl EventEmitter<Going> for Home {}

/// The section with the forecast.
const WEATHER: &str = "weather";

impl Home {
    pub fn new(backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let glances = places(cx)
            .into_iter()
            .copied()
            .filter_map(|section| section.glance.map(|glance| glance(window, cx)))
            .collect();
        on_doing(cx);
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        on_windows_change(cx, |_, cx| cx.notify()).detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe_in(&photo, window, |this, photo, window, cx| {
            let image = photo.update(cx, |photo, cx| photo.image(cx));
            // While the sharp one is on its way there is nothing new to say.
            if image.is_some() || photo.read(cx).words().is_none() {
                this.backdrop.update(cx, |backdrop, cx| backdrop.show(image, window, cx));
            }
            cx.notify();
        })
        .detach();
        hub_house_ui::follow_house(cx);
        let at_hand = cx.new(AtHand::new);
        Self {
            backdrop,
            photo,
            at_hand,
            glances,
            screens,
            sharing: cx.new(SharingPill::new),
            people: Loaded::Loading,
            known: remember::people(),
        }
    }

    /// Words right on the photo: a welcome, the one field for everything, and what the AI is doing.
    fn welcome(&self, is_narrow: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let now = ZonedDateTime::now();
        let name = &cx.global::<Account>().me.person.name;
        let first_name = name.split_whitespace().next().unwrap_or(name);
        let greeting = match now.hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let today = now.strftime("%A %-d %B").to_string();
        let words = match outlook(cx) {
            Some(outlook) => format!("{today}. {outlook}"),
            None => format!("{today}."),
        };
        let style = cx.style();
        let size = if is_narrow { px(30.) } else { style.metrics.display };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("today")
                    .self_start()
                    .text_body(&style)
                    .text_size(px(15.))
                    .text_color(gpui_kit::white())
                    .child(words)
                    // It says how the day will be, and there is more of that where the forecast is.
                    .when(sections::section(WEATHER).is_some(), |this| {
                        this.role(gpui_kit::Role::Link)
                            .cursor_pointer()
                            .hover(|this| this.underline())
                            .on_click(|_, _, cx| go_to(WEATHER, cx))
                    })
                    .rise("today", 0),
            )
            .child(
                div()
                    .heading(&style, size)
                    .text_color(gpui_kit::white())
                    .child(format!("{greeting}, {first_name}"))
                    .rise("greeting", 1),
            )
            .child(div().pt(px(14.)).w_full().max_w(px(440.)).child(ask_field(cx)).rise("ask", 2))
            .child(div().pt(px(8.)).w_full().max_w(px(440.)).child(self.at_hand.clone()))
    }

    /// What there is to know at home: the one thing about each screen that the AI made, and what is left to set up.
    fn at_home(&self, cx: &mut Context<Self>) -> Option<Div> {
        let mut lines: Vec<AnyElement> = Vec::new();
        // The hub works without it, but much of what it says about the day only fits once it knows.
        let nobody_said = *cx.global::<HomeLocation>() == HomeLocation::Nowhere;
        if nobody_said && cx.global::<Account>().me.role == Role::Owner {
            let ask = |_: &ClickEvent, window: &mut Window, cx: &mut App| locate::ask(window, cx);
            lines.push(line(
                "locate",
                Icon::Named("map-pin"),
                "Where is home?",
                "For the sun and the holidays",
                ask,
                cx,
            ));
        }
        if self.people.ready().is_some_and(|people| people.len() == 1) {
            let invite = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(PEOPLE.id, cx);
            lines.push(line("invite", Icon::People, "Invite the others", "Only you so far", invite, cx));
        }
        if let Some(AtHome { icon, big, small }) = hub_house_ui::at_home(cx) {
            let open = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(HOUSE.id, cx);
            lines.push(line("house", icon, big, small, open, cx));
        }
        for (screen, known) in self.screens.read(cx).glances() {
            let id = screen.id;
            let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
            let (big, small) = (known.big.clone(), known.small.clone());
            lines.push(line(("screen", id.as_u64_pair().1), hub_screens_ui::icon(&screen.icon), big, small, open, cx));
        }
        // As many as the other parts have.
        lines.truncate(2);
        (!lines.is_empty()).then(|| glance("At home", cx).children(lines))
    }

    /// Where the photo is from, for whoever wonders.
    fn caption(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let words = self.photo.read(cx).words()?;
        let style = cx.style();
        let (open, other) = (self.photo.clone(), self.photo.clone());
        let more = self.photo.read(cx).has_others();
        let menu = PhotoOfTheDay::menu(&self.photo, cx);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .p(px(2.))
                .rounded(style.metrics.card_radius)
                // Anything can be in this corner of a photo, and the words have to be read.
                .bg(gpui_kit::black().opacity(0.36))
                .child(on_photo(
                    div()
                        .id("photo-of-the-day")
                        .role(gpui_kit::Role::Link)
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(style.metrics.control_radius)
                        .text_body(&style)
                        .text_color(gpui_kit::white())
                        .hover(|this| this.bg(gpui_kit::white().opacity(0.16)))
                        .on_click(move |_, _, cx| open.update(cx, |photo, cx| photo.open(cx)))
                        .child(words),
                ))
                .when(more, |this| {
                    this.child(on_photo(
                        Button::icon_only("another-photo", Icon::Named("refresh-cw"), "Another photo")
                            .on_click(move |_, _, cx| other.update(cx, |photo, cx| photo.another(cx))),
                    ))
                })
                .child(on_photo(menu)),
        )
    }
}

/// Looks like a field, and opens the search over everything, which also asks the AI.
fn ask_field(cx: &App) -> impl IntoElement {
    let style = cx.style();
    let radius = style.metrics.card_radius;
    let c = style.colors.on_photo();
    div()
        .id("ask-anything")
        .role(gpui_kit::Role::Button)
        .aria_label("Search everything, or ask")
        .relative()
        .flex()
        .items_center()
        .gap(px(12.))
        .h(px(44.))
        .px(px(14.))
        .rounded(radius)
        .on_click(|_, _, cx| search::open(cx))
        .child(glass(radius))
        .child(div().absolute().inset_0().rounded(radius).hover(move |this| this.bg(c.subtle_pressed)).id("ask-light"))
        .child(Light::new("ask-light-itself", px(18.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .text_size(px(15.))
                .text_color(c.text_secondary)
                .child("Ask, search, or say what to do"),
        )
        .child(div().text_caption(&style).text_color(c.text_tertiary).child(keys("Ctrl+K")))
}

fn line(
    id: impl Into<ElementId>,
    icon: Icon,
    big: impl Into<SharedString>,
    small: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let (big, small) = (big.into(), small.into());
    let words = div()
        .flex_1()
        .min_w_0()
        .text_body(&style)
        .child(div().truncate().child(big.clone()))
        .child(div().truncate().text_color(style.colors.text_secondary).child(small.clone()));
    Tile::new(id, format!("{big}. {small}"), on_click)
        .child(div().flex().items_center().gap(px(12.)).child(icon.size(px(32.))).child(words))
        .into_any_element()
}

impl Home {
    /// Everything there is to open, like the programs on a computer.
    fn launchers(&self, room: Pixels, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut launchers: Vec<Launcher> = Vec::new();
        for section in places(cx) {
            let thing = section.thing();
            launchers.push(launcher(thing, section.create.map(|create| (section.id, create)), cx));
        }
        let made: Vec<_> = self.screens.read(cx).list().iter().map(|screen| screen.id).collect();
        for id in made {
            let thing = hub_screens_ui::thing(id, cx);
            launchers.push(launcher(thing, None, cx));
        }
        launchers.push(
            Launcher::new("settings", Icon::Settings, "Settings", |_, _, cx| desk::open_settings(None, cx))
                .open(own_section("settings", cx)),
        );
        const GAP: Pixels = px(2.);
        // In one row if they fit, and otherwise in as few full rows as it takes.
        let count = launchers.len() as f32;
        let fit = ((room + GAP) / (LEAST + GAP)).floor().max(1.);
        let rows = (count / fit).ceil();
        let columns = (count / rows).ceil();
        let width = ((room + GAP) / columns - GAP).floor();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(GAP)
            .children(launchers.into_iter().map(move |launcher| launcher.width(width)))
    }

    /// Who is here, and everybody else who uses this computer.
    fn profile(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Account { session, me } = cx.global::<Account>().clone();
        let others: Vec<Person> =
            self.known.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
        let mut options = vec![Picked::from("Your picture").icon(Icon::Smile)];
        for (index, person) in others.iter().enumerate() {
            let elsewhere = person.hub.key != session.hub().key();
            let option = Picked::from(person.name.clone()).person(person.id);
            let option = if elsewhere { option.note(person.hub.name.clone()) } else { option };
            options.push(if index == 0 { option.divided() } else { option });
        }
        let somebody = Picked::from("Somebody else").icon(Icon::PersonAdd);
        options.push(if others.is_empty() { somebody.divided() } else { somebody });
        options.push(Picked::from("Sign out").icon(Icon::SignOut).divided());
        let home = cx.entity().downgrade();
        let myself = me.person.clone();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let Some(index) = index.checked_sub(1) else { return choose_picture(myself.clone(), None, window, cx) };
            let home = home.clone();
            let go = move |going, cx: &mut App| drop(home.update(cx, |_, cx| cx.emit(going)));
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
        menu("profile", Profile::new("me", me.person.name, me.person.id), Anchor::TopRight, options, pick)
    }
}

/// What goes on while people do other things. There is nothing most of the time.
fn doing(cx: &App) -> Option<impl IntoElement + use<>> {
    let all = all_doing(cx);
    let first = all.first()?;
    let shares: Vec<f32> = all.iter().filter_map(|doing| doing.share).collect();
    let share = (!shares.is_empty()).then(|| shares.iter().sum::<f32>() / shares.len() as f32);
    let ring = Busy::new("busy", format!("{}, {}", first.name, first.words), share);
    let options = all.iter().map(|doing| Picked::from(doing.name.clone()).note(doing.words.clone())).collect();
    Some(menu("doing", ring, Anchor::TopRight, options, move |index, _, cx| {
        let open = all[index].open.clone();
        open(cx);
    }))
}

/// Opens a thing, or one more of it from its menu.
fn launcher(thing: Thing, create: Option<(&'static str, Create)>, cx: &App) -> Launcher {
    let key = thing.key.clone();
    let again = thing.clone();
    let id = SharedString::from(format!("open-{key}"));
    let icon = match thing.sign {
        Sign::Icon(icon) => icon,
        Sign::Face { .. } => Icon::Person,
    };
    Launcher::new(id, icon, thing.title.clone(), move |event: &ClickEvent, _, cx| {
        match event.modifiers().secondary(cx) {
            true => open_window(thing.clone(), cx),
            false => show(thing.clone(), cx),
        }
    })
    .open(own_section(&key, cx))
    .waiting(create.map_or(0, |(section, _)| Badges::of(section, cx)))
    .on_menu(move |at, window, cx| {
        let mut options =
            vec![Picked::from("Open").icon(icon), Picked::from("Open in a new window").icon(Icon::Window)];
        options.extend(create.map(|(_, create)| Picked::from(create.name).icon(Icon::Add).divided()));
        let thing = again.clone();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| match (index, create) {
            (0, _) => show(thing.clone(), cx),
            (2, Some((section, create))) => {
                go_to_and(section, move |window, cx| (create.make)(window, cx), cx);
            }
            _ => open_window(thing.clone(), cx),
        };
        open_menu(at, options, pick, window, cx);
    })
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let whole = window.viewport_size();
        let is_narrow = whole.width < NARROW;
        let edge = if is_narrow { CLOSE } else { EDGE };
        let bar = Toolbar::new("").bare().right(div().flex().children(doing(cx)));
        let bar = on_photo(bar.right(self.sharing.clone()).right(self.profile(cx)));
        let glances = self.glances.iter().cloned().map(IntoElement::into_any_element);
        let parts: Vec<_> = glances.chain(self.at_home(cx).map(IntoElement::into_any_element)).collect();
        // In a low window the photo and what there is to open come first.
        let has_room = whole.height > px(560.) || is_narrow;
        let parts = has_room.then(|| {
            div().flex().when(is_narrow, |this| this.flex_col()).gap(px(16.)).pb(px(10.)).children(
                parts.into_iter().enumerate().map(|(turn, part)| {
                    let part = div().flex_1().min_w_0().when(is_narrow, |this| this.flex_none()).child(part);
                    part.rise(("part", turn), turn + 3)
                }),
            )
        });
        let backdrop = self.backdrop.clone();
        let shelf = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .px(edge - INNER)
            .pt(px(18.))
            .pb(px(8.))
            .child(glass(px(0.)))
            // The photo ends where this begins.
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let foot = (window.viewport_size().height - bounds.top()).max(px(0.));
                        window.defer(cx, move |window, cx| {
                            backdrop.update(cx, |backdrop, cx| backdrop.end_above(foot, window, cx));
                        });
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div().relative().flex().flex_col().children(parts).child(
                    div()
                        .pt(px(8.))
                        .when(has_room, |this| this.border_t_1().border_color(style.colors.divider))
                        .child(self.launchers(whole.width - (edge - INNER) * 2., cx)),
                ),
            );
        div().id("home").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .min_h_full()
                .child(bar)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .justify_between()
                        .items_start()
                        .gap(px(24.))
                        .px(edge)
                        .pt(px(6.))
                        .pb(px(10.))
                        .child(on_photo(div().w_full().child(self.welcome(is_narrow, cx))))
                        .child(div().flex().w_full().justify_end().children(self.caption(cx))),
                )
                .child(shelf),
        )
    }
}
