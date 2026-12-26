//! Draws what can be on Home, each in the room that it has there.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, FontWeight, Pixels, SharedString, Size, Window, div, px,
};
use hub_app::{Account, go_to, go_to_screen};
use hub_calendar_ui::Beside;
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize, HomeThing};
use hub_day_ui::{in_words, my_day, private_tile};
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{ActiveStyle, HomeTile, Icon, Outlook, StyledText, outlook, sign, tile_message, wide};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use super::{Home, NARROW};
use crate::{locate, pages::PEOPLE};

/// In a window as wide as this, the greeting is larger.
const WIDE: Pixels = px(1500.);

/// The same for as long as it is on the page.
pub fn name(thing: &HomeThing) -> SharedString {
    format!("{:?}-{}", thing.kind, thing.id).into()
}

/// The section with the forecast.
const WEATHER: &str = "weather";

impl Home {
    /// Whether there is something to show of it. What a later hub knows about never has any.
    pub(super) fn has(&self, thing: &HomeThing, cx: &mut App) -> bool {
        if thing.kind == HomeKind::House {
            return hub_house_ui::has_devices(cx);
        }
        let today = self.today.read(cx);
        match thing.kind {
            HomeKind::Day => true,
            HomeKind::Upcoming => today.everybody().read(cx).is_known(),
            HomeKind::Schedule => !today.people(cx).is_empty(),
            HomeKind::Weather => today.forecast().is_some_and(|forecast| forecast.at(Timestamp::now()).is_some()),
            HomeKind::Notice => today.for_all_eyes().iter().any(|notice| notice.id == thing.id),
            HomeKind::Private => today.is_private_urgent(),
            HomeKind::Screen => {
                self.screens.read(cx).glances().iter().any(|(screen, _)| screen.id.to_string() == thing.id)
            }
            HomeKind::SetUp => set_up(&thing.id, Size::default(), cx).is_some(),
            HomeKind::Photo => self.photo.read(cx).words().is_some(),
            HomeKind::House | HomeKind::Theme | HomeKind::Other => false,
        }
    }

    /// None for as long as there is nothing to show.
    pub(super) fn draw_thing(
        &self,
        placed: &HomePlaced,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thing = &placed.thing;
        let today = &self.today;
        match thing.kind {
            HomeKind::Upcoming => {
                let day = today.read(cx);
                let line = (!self.is_on_page(HomeKind::Schedule, cx)).then(|| (day.date(), my_day(day, cx)));
                let beside = Beside { line, has_tasks: self.has_tasks(cx) };
                hub_calendar_ui::upcoming(day.everybody(), beside, room, cx)
            }
            HomeKind::Schedule => hub_day_ui::schedule(today.read(cx), room, cx),
            HomeKind::Weather => hub_weather_ui::on_home(today.read(cx).forecast()?, room, cx),
            HomeKind::House => hub_house_ui::on_home(room, cx),
            HomeKind::Notice => hub_day_ui::notice(today, &thing.id, room, cx),
            HomeKind::Private => {
                let home = cx.weak_entity();
                let show = move |window: &mut Window, cx: &mut App| {
                    let _ = home.update(cx, |home, cx| {
                        home.whole.update(cx, |whole, cx| whole.show_private(true, cx));
                        home.show_notices(true, window, cx);
                    });
                };
                private_tile(today, room, show, cx)
            }
            HomeKind::Screen => self.screen(&thing.id, room, cx),
            HomeKind::SetUp => set_up(&thing.id, room, cx),
            HomeKind::Photo => PhotoOfTheDay::framed(&self.photo, room, window, cx),
            HomeKind::Day | HomeKind::Theme | HomeKind::Other => None,
        }
    }

    /// Whether something is on the page as well.
    fn is_on_page(&self, kind: HomeKind, cx: &App) -> bool {
        self.front.read(cx).page().is_some_and(|page| page.things.iter().any(|placed| placed.thing.kind == kind))
    }

    /// Whether what is to do has a tile of its own.
    fn has_tasks(&self, cx: &App) -> bool {
        let Some(page) = self.front.read(cx).page() else { return false };
        let screens = page.things.iter().filter(|placed| placed.thing.kind == HomeKind::Screen);
        let mut screens = screens.filter_map(|placed| Uuid::parse_str(&placed.thing.id).ok());
        screens.any(|screen| hub_calendar_ui::has_tasks(self.today.read(cx).everybody(), screen, cx))
    }

    /// A welcome, and the day in a sentence. In the smaller size it is the day without the welcome.
    pub(super) fn headline(&self, size: HomeSize, corner: AnyElement, window: Pixels, cx: &App) -> AnyElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let is_large = size == HomeSize::Large;
        let Outlook { weather, notable, sun } = outlook(cx);
        let day = now.strftime("%A %-d %B").to_string();
        // Once is enough.
        let weather = weather.filter(|_| !self.is_on_page(HomeKind::Weather, cx));
        let notable = notable.filter(|_| window >= NARROW && is_large).map(str::to_owned);
        let words: Vec<String> = Some(day).into_iter().chain(weather).chain(notable).collect();
        let has_forecast = crate::sections::section(WEATHER).is_some_and(|section| section.is_for_me(cx));
        let line = div()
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
            .when(has_forecast && words.len() > 1, |this| {
                this.role(gpui_kit::Role::Button)
                    .hover(|this| this.bg(style.colors.subtle_hover))
                    .active(|this| this.bg(style.colors.subtle_pressed))
                    .on_click(|_, _, cx| go_to(WEATHER, cx))
            });
        let brief = self.today.read(cx).brief();
        let letters = if is_large { style.metrics.reading } else { style.metrics.body };
        // Its line is there before it is, because it comes a moment later and nothing should move for it.
        let brief = div()
            .max_w(wide(680.))
            .min_h(letters.line)
            .letters(letters)
            .children((!brief.pieces.is_empty()).then(|| in_words(brief, style.colors.text)));
        div()
            .flex()
            .flex_col()
            // Beside the words, because there is nothing around all of it that has a corner.
            .child(
                div().flex().items_center().gap(px(16.)).child(line).child(div().flex_none().my(px(-4.)).child(corner)),
            )
            .when(is_large, |this| this.child(greeting(&now, window, cx)))
            .child(brief.pt(px(if is_large { 6. } else { 2. })))
            .into_any_element()
    }

    /// What there is to do on a screen that the assistant made, or else what that says in a few words.
    fn screen(&self, id: &str, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
        let screens = self.screens.read(cx);
        let (screen, known) = screens.glances().into_iter().find(|(screen, _)| screen.id.to_string() == id)?;
        let id = screen.id;
        let icon = hub_screens_ui::icon(&screen.icon);
        let everybody = self.today.read(cx).everybody();
        if let Some(tasks) = hub_calendar_ui::to_do(everybody, id, (icon, &screen.name), room, cx) {
            return Some(tasks);
        }
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
        Some(message(("screen", id.as_u64_pair().1), icon, known.big.clone(), known.small.clone(), open, room, cx))
    }
}

fn greeting(now: &ZonedDateTime, window: Pixels, cx: &App) -> impl IntoElement + use<> {
    let name = &cx.global::<Account>().me.person.name;
    let first_name = name.split_whitespace().next().unwrap_or(name);
    let greeting = match now.hour() {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    };
    let size = match window {
        window if window < NARROW => 32.,
        window if window < WIDE => 44.,
        _ => 54.,
    };
    div()
        .heading(&cx.style(), px(size))
        .font_weight(FontWeight::NORMAL)
        .ml(px(-size * 0.04))
        .child(format!("{greeting}, {first_name}"))
}

/// Something that is left to do before the hub can do all that it could.
fn set_up(id: &str, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    Some(match id {
        "location" => {
            let ask = |_: &ClickEvent, window: &mut Window, cx: &mut App| locate::ask(window, cx);
            let icon = Icon::Named("map-pin");
            message("locate", icon, "Set your home's location", "For weather, sunrise and holidays", ask, room, cx)
        }
        "family" => {
            let invite = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(PEOPLE.id, cx);
            message("invite", Icon::People, "Invite your family", "You're the only one here", invite, room, cx)
        }
        _ => return None,
    })
}

fn message(
    id: impl Into<ElementId>,
    icon: Icon,
    title: impl Into<SharedString>,
    words: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    room: Size<Pixels>,
    cx: &App,
) -> AnyElement {
    let (title, words) = (title.into(), words.into());
    HomeTile::new(id, format!("{title}. {words}"), on_click)
        .child(tile_message(sign(icon.size(px(24.)).painted(), cx), title, words, room, cx))
        .into_any_element()
}
