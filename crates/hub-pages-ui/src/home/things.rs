//! The widgets on Home, which are those of the desktop, and what is above them: the greeting, and danger.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FontWeight, Pixels, SharedString, Size, Window, div, px};
use hub_app::{Account, go_to};
use hub_client::protocol::{
    front::{HomeKind, HomePlaced, HomeSize, HomeThing},
    notices::{Notice, Weight},
};
use hub_day_ui::{danger, in_words};
use hub_ui::{ActiveStyle, Outlook, StyledText, TILE_RADIUS, outlook, wide};
use hub_views::home;
use hub_widgets_ui::{Face, Kind};
use jiff::ZonedDateTime;

use super::{Home, NARROW};

/// In a window as wide as this, the greeting is larger.
const WIDE: Pixels = px(1500.);

/// The same for as long as it is on the page.
pub fn name(thing: &HomeThing) -> SharedString {
    match thing.kind {
        // All of them share one widget, whichever is the first.
        HomeKind::Notice => "notices".into(),
        kind => format!("{kind:?}-{}", thing.id).into(),
    }
}

/// The section with the forecast.
const WEATHER: &str = "weather";

impl Home {
    /// Whether there is something to show of it. What a later hub knows about never has any.
    pub(super) fn has(&self, thing: &HomeThing, cx: &mut App) -> bool {
        match thing.kind {
            HomeKind::Notice => self.today.read(cx).for_all_eyes().iter().any(|notice| notice.id == thing.id),
            _ => Kind::of_thing(thing).is_some_and(|kind| kind.has_something(cx)),
        }
    }

    /// The widget that shows it, in this much room.
    pub(super) fn face(&mut self, kind: Kind, room: Size<Pixels>, cx: &mut Context<Self>) -> Entity<Face> {
        let make = || {
            let home = cx.weak_entity();
            let show_notices = move |window: &mut Window, cx: &mut App| {
                let _ = home.update(cx, |home, cx| home.show_notices(true, window, cx));
            };
            cx.new(|cx| Face::new(kind.clone(), room, cx).on_home(show_notices))
        };
        let face = self.faces.entry(kind.clone()).or_insert_with(make).clone();
        face.update(cx, |face, cx| face.fit(room, cx));
        face
    }

    fn notice_of(&self, placed: &HomePlaced, cx: &App) -> Option<Notice> {
        let its = |notice: &Notice| placed.thing.kind == HomeKind::Notice && notice.id == placed.thing.id;
        self.today.read(cx).for_all_eyes().into_iter().find(its)
    }

    pub(super) fn is_dangerous(&self, placed: &HomePlaced, cx: &App) -> bool {
        self.notice_of(placed, cx).is_some_and(|notice| notice.weight == Weight::Danger)
    }

    /// That somebody may get hurt, if that is what it says. It is not one of several then.
    pub(super) fn danger(&self, placed: &HomePlaced, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice_of(placed, cx).filter(|notice| notice.weight == Weight::Danger)?;
        Some(danger(&self.today, &notice, TILE_RADIUS, cx))
    }

    /// Whether something is on the page as well.
    fn is_on_page(&self, kind: HomeKind, cx: &App) -> bool {
        self.front.read(cx).page().is_some_and(|page| page.things.iter().any(|placed| placed.thing.kind == kind))
    }

    /// A welcome, and the day in a sentence. In the smaller size it is the day without the welcome.
    pub(super) fn headline(&self, size: HomeSize, window: Pixels, cx: &App) -> AnyElement {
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
        let letters = if is_large { style.metrics.reading } else { style.for_reading(style.metrics.body) };
        // Its line is there before it is, because it comes a moment later and nothing should move for it.
        let brief = div()
            .max_w(wide(680.))
            .min_h(letters.line)
            .font_family(style.reading_font.clone())
            .letters(letters)
            .children((!brief.pieces.is_empty()).then(|| in_words(brief, style.colors.text)));
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(line)
            .when(is_large, |this| this.child(greeting(&now, window, cx)))
            .child(brief.pt(px(if is_large { 6. } else { 2. })))
            .into_any_element()
    }
}

fn greeting(now: &ZonedDateTime, window: Pixels, cx: &App) -> impl IntoElement + use<> {
    let size = match window {
        window if window < NARROW => 32.,
        window if window < WIDE => 44.,
        _ => 54.,
    };
    div()
        .heading(&cx.style(), px(size))
        .font_weight(FontWeight::NORMAL)
        .ml(px(-size * 0.04))
        .child(home::greeting(&cx.global::<Account>().me.person.name, now.hour()))
}
