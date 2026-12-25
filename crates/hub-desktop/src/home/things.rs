//! Draws what can be on Home, each in the size that was chosen for it.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, ElementId, FontWeight, Pixels, SharedString, Window, div, px};
use hub_app::{Account, go_to, go_to_screen};
use hub_calendar_ui::{board::faces, show_family};
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeSize, HomeThing};
use hub_day_ui::{day_line, in_words, private_tile};
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{ActiveStyle, Icon, Outlook, StyledText, Tile, outlook, pt, sign, tile_words, wide};
use jiff::ZonedDateTime;

use super::{Home, INNER, NARROW, SLIM, Up, WIDE};
use crate::{locate, pages::PEOPLE};

/// The same for as long as it is on the page.
pub fn name(thing: &HomeThing) -> SharedString {
    format!("{:?}-{}", thing.kind, thing.id).into()
}

/// The section with the forecast.
const WEATHER: &str = "weather";

impl Home {
    /// None for as long as there is nothing to show, and for what a later hub knows about.
    pub(super) fn draw_thing(
        &self,
        placed: &HomePlaced,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let HomePlaced { thing, size, .. } = placed;
        let today = &self.today;
        match thing.kind {
            HomeKind::Day => Some(self.day(*size, window.viewport_size().width, cx)),
            HomeKind::Upcoming => hub_calendar_ui::upcoming(today.read(cx).everybody(), *size, width, cx),
            HomeKind::Schedule => self.schedule(width, cx),
            HomeKind::Weather => hub_weather_ui::on_home(today.read(cx).forecast()?, *size, width, cx),
            HomeKind::House => hub_house_ui::on_home(*size, cx),
            HomeKind::Notice => hub_day_ui::notice(today, &thing.id, *size, cx),
            HomeKind::Private => {
                let home = cx.weak_entity();
                let show = move |window: &mut Window, cx: &mut App| {
                    let _ = home.update(cx, |home, cx| {
                        home.whole.update(cx, |whole, cx| whole.show_private(true, cx));
                        home.pull(Some(Up::Notices), window, cx);
                    });
                };
                private_tile(today, show, cx)
            }
            HomeKind::Screen => self.screen(&thing.id, cx),
            HomeKind::SetUp => set_up(&thing.id, cx),
            HomeKind::Photo => PhotoOfTheDay::framed(&self.photo, width, window, cx),
            HomeKind::Theme | HomeKind::Other => None,
        }
    }

    /// Whether something is on the page as well.
    fn has(&self, kind: HomeKind, cx: &App) -> bool {
        self.front.read(cx).page().is_some_and(|page| page.things.iter().any(|placed| placed.thing.kind == kind))
    }

    /// A welcome, and the day in a sentence. In the smaller size it is the day without the welcome.
    fn day(&self, size: HomeSize, window: Pixels, cx: &App) -> AnyElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let is_large = size == HomeSize::Large;
        let Outlook { weather, notable, sun } = outlook(cx);
        let day = now.strftime("%A %-d %B").to_string();
        // Once is enough.
        let weather = weather.filter(|_| !self.has(HomeKind::Weather, cx));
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
        let (letters, height) = if is_large { (16., 24.) } else { (14., 21.) };
        // Its line is there before it is, because it comes a moment later and nothing should move for it.
        let brief = div()
            .max_w(wide(680.))
            .min_h(pt(height))
            .text_size(pt(letters))
            .line_height(pt(height))
            .children((!brief.pieces.is_empty()).then(|| in_words(brief, style.colors.text)));
        div()
            .flex()
            .flex_col()
            .px(INNER)
            .map(|this| if is_large { this.pb(px(14.)) } else { this.py(px(10.)) })
            .child(div().flex().child(line))
            .when(is_large, |this| this.child(greeting(&now, window, cx)))
            .child(brief.pt(px(if is_large { 6. } else { 2. })))
            .into_any_element()
    }

    /// The day as a line, with everybody at the end of it.
    fn schedule(&self, width: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let today = self.today.read(cx);
        let people = today.people(cx);
        if people.is_empty() {
            return None;
        }
        let day = today.date();
        let line = day_line(today, move |_, cx| show_family(day, cx), cx);
        // In the evening it is about the next day already.
        let now = ZonedDateTime::now().date();
        let name = (day != now).then(|| {
            let name = hub_calendar_ui::day(day, now);
            div().flex_none().text_caption(&style).text_color(style.colors.text_tertiary).child(name)
        });
        let button = div()
            .id("family-schedule")
            .role(gpui_kit::Role::Button)
            .aria_label("Family schedule")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .px(px(10.))
            .mr(px(-10.))
            .rounded(style.metrics.control_radius)
            .text_body(&style)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .active(|this| this.bg(style.colors.subtle_pressed))
            .on_click(move |_, _, cx| show_family(day, cx))
            .child(div().flex().children(faces(&people)))
            .when(width >= NARROW, |this| this.child("Family schedule"));
        let row = div().flex().items_center().gap(px(12.)).px(INNER).py(px(4.));
        Some(row.children(name).child(line.flex_1().min_w_0()).child(button).into_any_element())
    }

    /// What a screen that the assistant made says in a few words.
    fn screen(&self, id: &str, cx: &App) -> Option<AnyElement> {
        let screens = self.screens.read(cx);
        let (screen, known) = screens.glances().into_iter().find(|(screen, _)| screen.id.to_string() == id)?;
        let id = screen.id;
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
        let icon = hub_screens_ui::icon(&screen.icon);
        Some(line(("screen", id.as_u64_pair().1), icon, known.big.clone(), known.small.clone(), open, cx))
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
        window if window < NARROW => 30.,
        window if window < SLIM => 36.,
        window if window < WIDE => 42.,
        _ => 52.,
    };
    div()
        .heading(&cx.style(), px(size))
        .font_weight(FontWeight::NORMAL)
        .ml(px(-size * 0.04))
        .child(format!("{greeting}, {first_name}"))
}

/// Something that is left to do before the hub can do all that it could.
fn set_up(id: &str, cx: &App) -> Option<AnyElement> {
    Some(match id {
        "location" => {
            let ask = |_: &ClickEvent, window: &mut Window, cx: &mut App| locate::ask(window, cx);
            let icon = Icon::Named("map-pin");
            line("locate", icon, "Set your home's location", "For weather, sunrise and holidays", ask, cx)
        }
        "family" => {
            let invite = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(PEOPLE.id, cx);
            line("invite", Icon::People, "Invite your family", "You're the only one here", invite, cx)
        }
        _ => return None,
    })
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
        .child(tile_words(sign(icon.size(px(24.)).painted(), cx), big, small, cx))
        .into_any_element()
}
