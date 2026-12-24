use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, AnyView, App, ClickEvent, Context, Div, ElementId, Entity,
    EventEmitter, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, ScrollHandle,
    SharedString, Task, Window, canvas, div, img, px,
};
use hub_app::{
    Account, Badges, Create, HomeLocation, Loaded, Sign, Thing, all_doing, go_to, go_to_and, go_to_screen, on_doing,
    on_windows_change, open_window, own_section, show,
};
use hub_chat_ui::AtHand;
use hub_client::protocol::{PersonSummary, Role};
use hub_day_ui::{Folded, Today, Whole, card, day_line, faces, in_words, tile};
use hub_files_ui::{PhotoOfTheDay, choose_picture};
use hub_house_ui::{AtHome, HOUSE};
use hub_messages_ui::SharingPill;
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, Backdrop, Busy, Icon, Launcher, Light, Outlook, Picked, Profile, Scene, StyledText, Tile, Toolbar,
    front, glance, has_scene, melt, menu, motion::Rise, open_menu, outlook, over_photo, pane, smooth, two_lines,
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
    updates::{self, NewVersion},
};

/// Between the words and the edges.
const EDGE: Pixels = px(40.);
/// What a part has around its words, to light up under the pointer.
const INNER: Pixels = px(12.);
/// The same as [`EDGE`] in a narrow window, which has no room to give away, and in a wide one, which has plenty.
const CLOSE: Pixels = px(20.);
const FAR: Pixels = px(72.);
/// Narrower than this, everything stands in one column, for a window at the edge of the screen.
const NARROW: Pixels = px(620.);
/// With less than this, the parts of the day beside each other are slim.
const SLIM: Pixels = px(960.);
const WIDE: Pixels = px(1500.);
/// The least and the most that something to open is wide.
const LEAST: Pixels = px(63.);
const MOST: Pixels = px(132.);
/// The same for a part of what there is to know, with the gap beside it.
const PART: Pixels = px(320.);
const BETWEEN: Pixels = px(16.);
/// As high as what there is to know is beside each other: quiet words, and two [`Tile`]s.
const PARTS: Pixels = px(146.);
/// Around the things to open.
const DOCK: Pixels = px(6.);
/// How high one row of it is.
const ROW: Pixels = px(74.);
/// The photo begins to melt so far above the line of the day, which is a little above the first words. That does not
/// depend on how much there is to say, so that the photo stays where it is.
const ABOVE: Pixels = px(272.);
/// The same where the field is below the words and not beside them.
const FAR_ABOVE: Pixels = px(340.);

/// Longer than the sheet takes to go up or down.
const GLIDES: Duration = Duration::from_millis(260);

/// Where you start: a photo of yours, which melts into soft and dark colours of its own. On them are a welcome, the day
/// as a line, who wrote, what is next, what there is to know, and all there is to open. The line can be pulled up to see
/// everybody's day.
pub struct Home {
    backdrop: Entity<Backdrop>,
    photo: Entity<PhotoOfTheDay>,
    scene: Option<Scene>,
    at_hand: Entity<AtHand>,
    /// What the sections have to show, and whether it can wait for a wider window.
    glances: Vec<(AnyView, bool)>,
    screens: Entity<Screens>,
    /// That others see where this person is right now, which should never be a surprise.
    sharing: Entity<SharingPill>,
    people: Loaded<Vec<PersonSummary>>,
    today: Entity<Today>,
    /// Everybody's day, and whether the sheet is up to show it.
    whole: Entity<Whole>,
    is_up: bool,
    /// While the sheet goes up or down.
    glides: Option<Task<()>>,
    /// What is on the sheet rises when somebody comes here. After it was covered by everybody's day, it is just there.
    is_new: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// How far down the window the photo begins to melt.
    melts: Rc<Cell<Pixels>>,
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
            .filter_map(|section| Some((section.glance?(window, cx), section.glance_can_wait)))
            .collect();
        on_doing(cx);
        updates::on_news(cx);
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Account>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Badges>(|_, cx| cx.notify()).detach();
        on_windows_change(cx, |_, cx| cx.notify()).detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe_in(&photo, window, |this, _, window, cx| this.show_photo(window, cx)).detach();
        // A larger window can show more of it.
        cx.observe_window_bounds(window, Self::show_photo).detach();
        hub_house_ui::follow_house(cx);
        let at_hand = cx.new(AtHand::new);
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this, _, cx| this.today.update(cx, Today::improve)).detach();
        let whole = cx.new(|cx| Whole::new(true, cx));
        cx.subscribe_in(&whole, window, |this, _, Folded, window, cx| this.pull(false, window, cx)).detach();
        Self {
            backdrop,
            photo,
            scene: None,
            at_hand,
            glances,
            screens,
            sharing: cx.new(SharingPill::new),
            people: Loaded::Loading,
            today,
            whole,
            is_up: false,
            glides: None,
            is_new: true,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            melts: Rc::default(),
            known: remember::people(),
        }
    }

    fn show_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pixels = window.viewport_size().width.as_f32() * window.scale_factor();
        let scene = self.photo.update(cx, |photo, cx| photo.scene(pixels, cx));
        // While the first picture is on its way there is nothing new to say.
        if scene.is_some() || self.photo.read(cx).words().is_none() {
            self.scene = scene.clone();
            self.backdrop.update(cx, |backdrop, cx| backdrop.show(scene, window, cx));
        }
        cx.notify();
    }

    /// Pulls the sheet up to show everybody's day, or lets it down again.
    fn pull(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_up == up {
            return;
        }
        (self.is_up, self.is_new) = (up, false);
        self.glides = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GLIDES).await;
            let _ = this.update(cx, |this, cx| {
                this.glides = None;
                if !this.is_up {
                    this.whole.update(cx, Whole::begin_again);
                }
                cx.notify();
            });
        }));
        if up {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn rising(&self, part: Div, id: impl Into<ElementId>, turn: usize) -> AnyElement {
        match self.is_new {
            true => part.rise(id, turn).into_any_element(),
            // Under the same id, or everything in it would begin anew.
            false => part.with_animation(id, Animation::new(GLIDES), |part, _| part).into_any_element(),
        }
    }

    /// Where the photo melts: a welcome, the day in a sentence, the one field for everything, and what the AI is doing.
    /// `beside` is how wide the field is where it stands beside the words.
    fn welcome(&self, window: Pixels, beside: Pixels, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let name = &cx.global::<Account>().me.person.name;
        let first_name = name.split_whitespace().next().unwrap_or(name);
        let greeting = match now.hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let (is_narrow, is_slim) = (window < NARROW, window < SLIM);
        let size = match window {
            window if window < NARROW => 30.,
            window if window < SLIM => 34.,
            window if window < WIDE => 42.,
            _ => 52.,
        };
        let Outlook { weather, notable, sun } = outlook(cx);
        let day = now.strftime("%A %-d %B").to_string();
        let notable = notable.filter(|_| !is_narrow).map(str::to_owned);
        let words: Vec<String> = Some(day).into_iter().chain(weather).chain(notable).collect();
        let today = div()
            .id("today")
            .min_w_0()
            .truncate()
            .mx(px(-8.))
            .px(px(8.))
            .py(px(2.))
            .rounded(style.metrics.control_radius)
            .text_body(&style)
            .text_color(style.colors.text_secondary)
            .child(words.join("  ·  "))
            .when_some(sun, |this, sun| this.tooltip(move |window, cx| Tooltip::new(sun.clone()).build(window, cx)))
            // It says how the day will be, and there is more of that where the forecast is.
            .when(sections::section(WEATHER).is_some(), |this| {
                this.role(gpui_kit::Role::Button)
                    .hover(|this| this.bg(style.colors.subtle_hover))
                    .active(|this| this.bg(style.colors.subtle_pressed))
                    .on_click(|_, _, cx| go_to(WEATHER, cx))
            });
        let greeting = div()
            .heading(&style, px(size))
            .font_weight(FontWeight::NORMAL)
            .ml(px(-size * 0.04))
            .child(format!("{greeting}, {first_name}"));
        let brief = self.today.read(cx).brief();
        let brief = (!brief.pieces.is_empty()).then(|| {
            div()
                .pt(px(4.))
                .max_w(px(680.))
                .text_size(px(16.))
                .line_height(px(24.))
                .child(in_words(brief, style.colors.text))
                .rise("brief-words", 2)
        });
        // Its line is there before it is, because it comes a moment later and nothing should move for it.
        let brief = div().min_h(px(28.)).child(smooth("brief").children(brief));
        let hello = div().flex().flex_col().min_w_0().child(self.rising(div().flex().child(today), "today-rises", 0));
        let hello = hello.child(self.rising(div().child(greeting), "greeting", 1));
        let ask = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .map(|this| if is_narrow { this.w_full() } else { this.w(beside) })
            .child(self.at_hand.clone())
            .child(ask_field(!is_slim, cx));
        let ask = self.rising(ask, "ask", 2);
        // Beside each other as long as there is room for both.
        match (is_narrow, is_slim) {
            (true, _) => div().flex().flex_col().child(hello).child(brief).child(div().pt(px(14.)).child(ask)),
            (_, true) => {
                let first = div().flex().items_end().justify_between().gap(px(20.)).child(hello).child(ask);
                div().flex().flex_col().child(first).child(brief.pt(px(6.)))
            }
            _ => {
                let hello = hello.flex_1().child(brief);
                div().flex().items_end().justify_between().gap(px(48.)).child(hello).child(ask)
            }
        }
    }

    /// What there is to know at home: what needs somebody, what is left to set up, and the one thing about the house and
    /// about each screen that the AI made.
    fn at_home(&self, is_slim: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let home = cx.weak_entity();
        let all = move |window: &mut Window, cx: &mut App| {
            let _ = home.update(cx, |home, cx| home.pull(true, window, cx));
        };
        if let Some(card) = card(&self.today, is_slim, all, cx) {
            return Some(card);
        }
        let mut lines: Vec<AnyElement> = Vec::new();
        if let NewVersion::Here { news, .. } = cx.global::<NewVersion>() {
            let small = news.first().cloned().unwrap_or_else(|| "Your open windows will be restored".into());
            let use_it = |_: &ClickEvent, _: &mut Window, cx: &mut App| updates::use_it(cx);
            lines.push(line("new-version", Icon::Sparkle, "Update the app", small, use_it, cx));
        }
        // The hub works without it, but much of what it says about the day only fits once it knows.
        let nobody_said = *cx.global::<HomeLocation>() == HomeLocation::Nowhere;
        if nobody_said && cx.global::<Account>().me.role == Role::Owner {
            let ask = |_: &ClickEvent, window: &mut Window, cx: &mut App| locate::ask(window, cx);
            lines.push(line(
                "locate",
                Icon::Named("map-pin"),
                "Set your home's location",
                "For weather, sunrise and holidays",
                ask,
                cx,
            ));
        }
        if self.people.ready().is_some_and(|people| people.len() == 1) {
            let invite = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(PEOPLE.id, cx);
            lines.push(line("invite", Icon::People, "Invite your family", "You're the only one here", invite, cx));
        }
        lines.extend(tile(&self.today, cx));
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
        (!lines.is_empty()).then(|| glance("Home", cx).children(lines).into_any_element())
    }

    /// The day as a line, and at its end the way to everybody's.
    fn day_line(&self, is_narrow: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let today = self.today.read(cx);
        let people = today.people(cx);
        let up = cx.listener(|this, _: &(), window, cx| this.pull(true, window, cx));
        let line = day_line(today, move |window, cx| up(&(), window, cx), cx);
        // In the evening it is about the next day already.
        let (day, now) = (today.date(), ZonedDateTime::now().date());
        let name = (day != now).then(|| {
            let name = hub_calendar_ui::day(day, now);
            div().flex_none().text_caption(&style).text_color(style.colors.text_tertiary).child(name)
        });
        let button = div()
            .id("everybodys-day")
            .role(gpui_kit::Role::Button)
            .aria_label("Family schedule")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .pl(px(12.))
            .pr(px(8.))
            .mr(px(-8.))
            .rounded(style.metrics.control_radius)
            .text_body(&style)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .active(|this| this.bg(style.colors.subtle_pressed))
            .on_click(cx.listener(|this, _, window, cx| this.pull(true, window, cx)))
            .child(div().flex().children(faces(&people)))
            .when(!is_narrow, |this| this.child("Family schedule"))
            .child(Icon::ChevronUp.size(px(12.)).text_color(style.colors.text_secondary));
        div().flex().items_center().gap(px(12.)).children(name).child(line.flex_1().min_w_0()).child(button)
    }
}

/// Looks like a field, and opens the search over everything, which also asks the AI.
fn ask_field(has_room: bool, cx: &App) -> impl IntoElement {
    let style = cx.style();
    let radius = style.metrics.card_radius;
    let c = &style.colors;
    let (over, pressed) = (c.subtle_hover, c.subtle_pressed);
    div()
        .id("ask-anything")
        .role(gpui_kit::Role::Button)
        .aria_label("Search or ask anything")
        .relative()
        .flex()
        .items_center()
        .gap(px(12.))
        .h(px(44.))
        .px(px(14.))
        .rounded(radius)
        .on_click(|_, _, cx| search::open(cx))
        .child(pane(radius))
        .child(
            div()
                .id("ask-light")
                .absolute()
                .inset_0()
                .rounded(radius)
                .hover(move |this| this.bg(over))
                .active(move |this| this.bg(pressed)),
        )
        .child(Light::new("ask-light-itself", px(18.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .text_color(c.text_secondary)
                .child("Search or ask anything"),
        )
        .when(has_room, |this| this.child(div().text_caption(&style).text_color(c.text_tertiary).child(keys("Ctrl+K"))))
}

fn line(
    id: impl Into<ElementId>,
    icon: Icon,
    big: impl Into<SharedString>,
    small: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let (big, small) = (big.into(), small.into());
    Tile::new(id, format!("{big}. {small}"), on_click)
        .child(two_lines(front(icon.size(px(32.))), big, small, false, cx))
        .into_any_element()
}

impl Home {
    /// Everything there is to open, like the programs on a computer.
    ///
    /// In how many rows they are comes with it.
    fn launchers(&self, room: Pixels, cx: &mut Context<Self>) -> (impl IntoElement + use<>, f32) {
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
        let room = room - DOCK * 2.;
        let count = launchers.len() as f32;
        let fit = ((room + GAP) / (LEAST + GAP)).floor().max(1.);
        let rows = (count / fit).ceil();
        let columns = (count / rows).ceil();
        let width = ((room + GAP) / columns - GAP).floor().min(MOST);
        let goes = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let (is_on, steps) = match event.keystroke.key.as_str() {
                "right" => (true, 1),
                "left" => (false, 1),
                "down" if rows > 1. => (true, columns as usize),
                "up" if rows > 1. => (false, columns as usize),
                _ => return,
            };
            cx.stop_propagation();
            (0..steps).for_each(|_| if is_on { window.focus_next(cx) } else { window.focus_prev(cx) });
        };
        let dock = div().flex().justify_center().child(
            div().relative().p(DOCK).on_key_down(goes).child(pane(cx.style().metrics.card_radius + DOCK)).child(
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .gap(GAP)
                    .w((width + GAP) * columns - GAP)
                    .children(launchers.into_iter().map(move |launcher| launcher.width(width))),
            ),
        );
        (dock, rows)
    }

    /// Who is here, and everybody else who uses this computer.
    fn profile(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Account { session, me } = cx.global::<Account>().clone();
        let others: Vec<Person> =
            self.known.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
        let mut options = vec![Picked::from("Change picture").icon(Icon::Smile)];
        for (index, person) in others.iter().enumerate() {
            let elsewhere = person.hub.key != session.hub().key();
            let option = Picked::from(person.name.clone()).person(person.id);
            let option = if elsewhere { option.note(person.hub.name.clone()) } else { option };
            options.push(if index == 0 { option.divided() } else { option });
        }
        let somebody = Picked::from("Switch user").icon(Icon::PersonAdd);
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
        let mut options = vec![Picked::from("Open").icon(icon), Picked::from("Open in new window").icon(Icon::Window)];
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
        match has_scene(cx) {
            // It is dark behind all of it, whether the app is light or dark.
            true => over_photo(cx, |cx| self.draw(window, cx)).into_any_element(),
            false => self.draw(window, cx).into_any_element(),
        }
    }
}

impl Home {
    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let whole = window.viewport_size();
        let is_narrow = whole.width < NARROW;
        let edge = match whole.width {
            width if width < NARROW => CLOSE,
            width if width < WIDE => EDGE,
            _ => FAR,
        };
        // Where the photo is from, for whoever wonders.
        let caption = PhotoOfTheDay::menu(&self.photo, whole.width > px(480.), cx);
        let bar = Toolbar::new("").bare().right(div().flex().children(doing(cx)));
        let bar = bar.right(self.sharing.clone()).right(self.profile(cx));
        let bar = caption.into_iter().fold(bar, Toolbar::left);
        let at_home = self.at_home(!is_narrow && whole.width < SLIM, cx);
        // Side by side there is only room for so many. Below each other they are all there.
        let room = whole.width - edge * 2.;
        let fit = (room / PART) as usize;
        let count = self.glances.len() + usize::from(at_home.is_some());
        let mut too_many = if is_narrow { 0 } else { count.saturating_sub(fit) };
        let mut glances: Vec<AnyElement> = Vec::new();
        for (glance, can_wait) in self.glances.iter().rev() {
            if *can_wait && too_many > 0 {
                too_many -= 1;
            } else {
                glances.push(glance.clone().into_any_element());
            }
        }
        let parts: Vec<_> = glances.into_iter().rev().chain(at_home).collect();
        // The field above them begins where the last one does.
        let columns = parts.len().max(1) as f32;
        let last = (room + INNER * 2. - BETWEEN * (columns - 1.)) / columns - INNER * 2.;
        let beside = if whole.width < SLIM { px(250.) } else { last.clamp(px(280.), px(420.)) };
        // In a low window the photo and what there is to open come first.
        let has_room = whole.height > px(560.) || is_narrow;
        let parts = has_room.then(|| {
            div()
                .flex()
                .when(is_narrow, |this| this.flex_col())
                // As high as they can get beside each other, so that nothing moves when one of them has less to say.
                .when(!is_narrow, |this| this.min_h(PARTS))
                .gap(BETWEEN)
                .pt(px(10.))
                .children(parts.into_iter().enumerate().map(|(turn, part)| {
                    let part = div().flex_1().min_w_0().when(is_narrow, |this| this.flex_none()).child(part);
                    self.rising(part, ("part", turn), turn + 3)
                }))
        });
        self.whole.update(cx, |all, _| all.set_width(room));
        let line = div().px(INNER).pt(px(12.)).child(self.day_line(is_narrow, cx));
        let day = div().px(INNER).pt(px(10.)).child(self.whole.clone());
        let (dock, rows) = self.launchers(room + INNER * 2., cx);
        // It stays where it is while the page moves, like the taskbar, unless that leaves too little of the page.
        let is_fixed = !is_narrow && rows * ROW < whole.height * 0.3;
        let dock = div().flex_none().px(edge - INNER).pt(px(12.)).pb(px(16.)).child(dock);
        let (fixed, moving) = if is_fixed { (Some(dock), None) } else { (None, Some(dock)) };
        let shelf = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .child(self.melting(is_narrow))
            .child(
                div()
                    .px(edge - INNER)
                    .child(smooth("day").folded(!self.is_up).child(day))
                    .child(smooth("line").folded(self.is_up).child(line))
                    .child(smooth("parts").folded(self.is_up).children(parts)),
            )
            .children(moving);
        let lets_go = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.is_up && event.keystroke.key == "escape" {
                this.pull(false, window, cx);
            }
        });
        let photo = self.photo.clone();
        let has_scene = has_scene(cx);
        // Where nothing is behind the page, the photo is a picture on it.
        let framed = self.scene.clone().filter(|_| !has_scene).map(|Scene { picture, .. }| {
            let radius = cx.style().metrics.card_radius;
            let picture = img(picture).absolute().inset_0().size_full().object_fit(ObjectFit::Cover).rounded(radius);
            div().relative().flex_1().min_h_0().mb(px(20.)).child(picture)
        });
        let picture = div()
            .id("photo")
            .flex()
            .flex_col()
            .flex_1()
            .justify_end()
            .px(edge)
            // In a narrow window the page is longer than the window, and there is some of the photo all the same.
            .pt(px(match (has_scene, is_narrow) {
                (true, true) => 150.,
                (true, false) => 24.,
                (false, _) => 4.,
            }))
            // What there is to do with it is where it is, like on a desktop.
            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                PhotoOfTheDay::open_menu(&photo, event.position, window, cx);
            })
            // A click beside everybody's day lets it down.
            .when(self.is_up, |this| this.on_click(cx.listener(|this, _, window, cx| this.pull(false, window, cx))))
            .children(framed)
            .child(self.welcome(whole.width, beside, cx));
        let page = div()
            .id("page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().relative().flex().flex_col().min_h_full().child(picture).child(shelf));
        div()
            .id("home")
            .track_focus(&self.focus)
            .on_key_down(lets_go)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .when(has_scene, |this| this.child(melt(self.melts.clone(), window, cx)))
            .child(div().relative().flex_none().child(bar))
            .child(page)
            .children(fixed)
    }

    /// Finds out where the photo begins to melt, which goes by where the line of the day is.
    fn melting(&self, is_narrow: bool) -> impl IntoElement + use<> {
        let above = if is_narrow { FAR_ABOVE } else { ABOVE };
        let (melts, scroll) = (self.melts.clone(), self.scroll.clone());
        // The photo stays as it is while everybody's day slides over it.
        let backdrop = (!self.is_up && self.glides.is_none()).then(|| self.backdrop.clone());
        let find = move |bounds: gpui_kit::Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            melts.set(bounds.top() - above);
            let Some(backdrop) = backdrop else { return };
            let down = bounds.top() - above - scroll.offset().y;
            window.defer(cx, move |window, cx| {
                backdrop.update(cx, |backdrop, cx| backdrop.melt_from(Some(down), window, cx));
            });
        };
        canvas(find, |_, (), _, _| {}).absolute().inset_0()
    }
}
