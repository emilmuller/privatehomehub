use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyView, App, ClickEvent, Context, ElementId, Entity, EventEmitter, Pixels, SharedString,
    Window, div, px,
};
use hub_app::{
    Account, Badges, Create, HomeLocation, Loaded, Section, Thing, go_to, go_to_and, go_to_screen, on_windows_change,
    open_window, own_section, show,
};
use hub_client::protocol::{PersonSummary, Role};
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Button, Icon, Launcher, Picked, Profile, StyledText, Tile, Toolbar, glass, menu, motion::Rise,
    open_menu, outlook,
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
    sections::places,
    share,
};

/// Between the tiles and the edges.
const EDGE: Pixels = px(28.);
/// The same in a narrow window, which has no room to give away.
const CLOSE: Pixels = px(14.);
/// Narrower than this, everything stands in one column, for a window at the edge of the screen.
const NARROW: Pixels = px(620.);
const GAP: Pixels = px(12.);
/// What a tile needs to say something.
const TILE: Pixels = px(200.);

/// Where you start: the house, a warm welcome, the one thing to know about everything else, and all there is to open.
pub struct Home {
    glances: Vec<(Section, AnyView)>,
    screens: Entity<Screens>,
    people: Loaded<Vec<PersonSummary>>,
    /// Everybody who uses this computer.
    known: Vec<Person>,
}

impl EventEmitter<Going> for Home {}

impl Home {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let glances = places(cx)
            .into_iter()
            .copied()
            .filter_map(|section| section.glance.map(|glance| (section, glance(window, cx))))
            .collect();
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        on_windows_change(cx, |_, cx| cx.notify()).detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Self { glances, screens, people: Loaded::Loading, known: remember::people() }
    }

    fn greeting(&self, is_narrow: bool, cx: &Context<Self>) -> impl IntoElement {
        let style = cx.style();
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
            None => today,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .map(|this| if is_narrow { this.text_title(&style) } else { this.text_display(&style) })
                    .child(format!("{greeting}, {first_name}"))
                    .rise("greeting", 0),
            )
            .child(
                div().text_body(&style).when(!is_narrow, |this| this.text_size(px(16.))).child(words).rise("today", 2),
            )
    }

    fn tile(&self, turn: usize, (section, view): &(Section, AnyView), cx: &Context<Self>) -> AnyElement {
        let (id, name) = (section.id, section.name);
        place(
            turn,
            Tile::new(id, format!("Open {name}"), move |_, _, cx| go_to(id, cx))
                .child(tile_name(section.icon, name, cx))
                .child(view.clone()),
        )
    }

    /// Small things to know or to do. There may be many of them, so they leave the house in view.
    fn notes(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        let mut notes = Vec::new();
        // The hub works without it, but much of what it says about the day only fits once it knows.
        let nobody_said = *cx.global::<HomeLocation>() == HomeLocation::Nowhere;
        if nobody_said && cx.global::<Account>().me.role == Role::Owner {
            let ask = |_: &ClickEvent, window: &mut Window, cx: &mut App| locate::ask(window, cx);
            notes.push(note("locate", Icon::Place, "Where is home?", "For the sun and the holidays", ask, cx));
        }
        if self.people.ready().is_some_and(|people| people.len() == 1) {
            let invite = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(PEOPLE.id, cx);
            notes.push(note("invite", Icon::PersonAdd, "Invite the others", "Only you so far", invite, cx));
        }
        // The one thing to know about each screen that the AI made, if it has one.
        for (screen, glance) in self.screens.read(cx).glances() {
            let id = screen.id;
            let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
            let icon = hub_screens_ui::icon(&screen.icon);
            let (big, small) = (glance.big.clone(), glance.small.clone());
            notes.push(note(("screen", id.as_u64_pair().1), icon, big, small, open, cx));
        }
        // Next to the roof. In a low window they only get one row.
        let beside = window.viewport_size().height > px(700.);
        let notes: Vec<_> = notes
            .into_iter()
            .enumerate()
            .map(|(turn, note)| div().child(note).rise(("note", turn), turn + 3))
            .collect();
        (!notes.is_empty())
            .then(|| div().flex().flex_wrap().gap(px(10.)).when(beside, |this| this.max_w(px(420.))).children(notes))
    }
}

fn note(
    id: impl Into<ElementId>,
    icon: Icon,
    big: impl Into<SharedString>,
    small: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Tile {
    let style = cx.style();
    let (big, small) = (big.into(), small.into());
    Tile::new(id, format!("{big}. {small}"), on_click)
        .slim()
        .child(icon.size(px(16.)).flex_none().text_color(style.colors.accent_text))
        .child(div().text_strong(&style).whitespace_nowrap().child(big))
        .child(div().max_w(px(180.)).text_caption(&style).truncate().child(small))
}

/// Where a tile stands, and when it appears.
fn place(turn: usize, tile: Tile) -> AnyElement {
    div().flex().flex_1().min_w_0().child(tile).rise(("tile", turn), turn + 2).into_any_element()
}

/// Puts the tiles in as few rows as they fit in, with about the same number in each.
fn rows(tiles: Vec<AnyElement>, width: Pixels) -> impl IntoElement {
    let fit = ((width + GAP) / (TILE + GAP)).max(1.) as usize;
    let columns = tiles.len().div_ceil(tiles.len().div_ceil(fit).max(1)).max(1);
    let mut tiles = tiles.into_iter().peekable();
    let mut rows = Vec::new();
    while tiles.peek().is_some() {
        rows.push(div().flex().gap(GAP).children(tiles.by_ref().take(columns)));
    }
    div().flex().flex_col().gap(GAP).children(rows)
}

fn tile_name(icon: Icon, name: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .pb(px(16.))
        .child(icon.size(px(17.)).text_color(style.colors.accent_text))
        .child(div().text_strong(&style).truncate().child(name.into()))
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
        // In a narrow window they stand in full rows.
        let room = room - px(14.);
        let width = if (Launcher::WIDTH + GAP) * (launchers.len() as f32) <= room {
            Launcher::WIDTH
        } else {
            let columns = (room / (px(64.) + GAP)).floor().max(1.);
            room / columns - GAP
        };
        let is_row = width == Launcher::WIDTH;
        let launchers = launchers.into_iter().map(move |launcher| launcher.width(width));
        let radius = cx.style().metrics.card_radius;
        div()
            .relative()
            .flex()
            .flex_none()
            .child(glass(radius))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .when(is_row, |this| this.justify_center())
                    .flex_1()
                    .gap(GAP)
                    .p(px(6.))
                    .children(launchers),
            )
            .rise("launchers", 6)
    }

    /// Who is here, and everybody else who uses this computer.
    fn profile(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Account { session, me } = cx.global::<Account>().clone();
        let others: Vec<Person> =
            self.known.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
        let mut options: Vec<Picked> = Vec::new();
        for person in &others {
            let elsewhere = person.hub.key != session.hub().key();
            let option = Picked::from(person.name.clone()).person();
            options.push(if elsewhere { option.note(person.hub.name.clone()) } else { option });
        }
        options.push(Picked::from("Somebody else").icon(Icon::PersonAdd));
        options.push(Picked::from("Sign out").icon(Icon::SignOut).divided());
        let home = cx.entity().downgrade();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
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
        menu("profile", Profile::new("me", me.person.name), Anchor::TopRight, options, pick)
    }
}

/// Opens a thing, or one more of it from its menu.
fn launcher(thing: Thing, create: Option<(&'static str, Create)>, cx: &App) -> Launcher {
    let key = thing.key.clone();
    let again = thing.clone();
    let id = SharedString::from(format!("open-{key}"));
    Launcher::new(id, thing.icon, thing.title.clone(), move |event: &ClickEvent, _, cx| {
        match event.modifiers().secondary(cx) {
            true => open_window(thing.clone(), cx),
            false => show(thing.clone(), cx),
        }
    })
    .open(own_section(&key, cx))
    .waiting(create.map_or(0, |(section, _)| Badges::of(section, cx)))
    .on_menu(move |at, window, cx| {
        let mut options =
            vec![Picked::from("Open").icon(again.icon), Picked::from("Open in a new window").icon(Icon::Window)];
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
        let whole = window.viewport_size().width;
        let is_narrow = whole < NARROW;
        let edge = if is_narrow { CLOSE } else { EDGE };
        let tiles: Vec<_> = self.glances.iter().enumerate().map(|(i, glance)| self.tile(i, glance, cx)).collect();
        let body = div().id("home").flex_1().min_h_0().w_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .justify_between()
                .min_h_full()
                .gap(if is_narrow { px(20.) } else { px(40.) })
                .px(edge)
                .pt(px(14.))
                .pb(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(22.))
                        .child(self.greeting(is_narrow, cx))
                        .children(self.notes(window, cx)),
                )
                .child(rows(tiles, whole - edge * 2.)),
        );
        let search = Button::new("search", if is_narrow { "Search" } else { "Search everything" })
            .icon(Icon::Search)
            .hint(keys("Ctrl+K"))
            .on_click(|_, _, cx| search::open(cx));
        // The sky goes on behind the title bar.
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(Toolbar::new("").bare().right(search).right(self.profile(cx)))
            .child(body)
            .child(div().flex_none().px(edge).pb(edge).child(self.launchers(whole - edge * 2., cx)))
    }
}
