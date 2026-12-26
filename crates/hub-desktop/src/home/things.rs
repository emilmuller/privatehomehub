//! Draws what can be on Home, in the room that it has there.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, FontWeight, Pixels, SharedString, Size, Window, div, px};
use hub_app::{Account, go_to, go_to_screen};
use hub_client::protocol::{
    front::{HomeKind, HomePlaced, HomeSize, HomeThing},
    notices::{Notice, Weight},
};
use hub_day_ui::{Columns, danger, in_words, notice_alone, notice_row};
use hub_files_ui::PhotoOfTheDay;
use hub_posts_ui::WallWidget;
use hub_ui::{
    ActiveStyle, HomeTile, Icon, Outlook, StyledText, TILE_RADIUS, TILE_ROW, high, outlook, tile_figure, tile_icon,
    tile_more, tile_name, tile_row, wide,
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use super::{Home, NARROW, tiles::Pane};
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
            HomeKind::Screen => {
                self.screens.read(cx).glances().iter().any(|(screen, _)| screen.id.to_string() == thing.id)
            }
            HomeKind::SetUp => SetUp::of(&thing.id).is_some(),
            HomeKind::Photo => self.photo.read(cx).words().is_some(),
            HomeKind::Wall => WallWidget::has_notes(cx),
            HomeKind::House | HomeKind::Background | HomeKind::Other => false,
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
            HomeKind::Upcoming => hub_calendar_ui::upcoming(today.read(cx).everybody(), self.has_tasks(cx), room, cx),
            HomeKind::Schedule => hub_day_ui::schedule(today.read(cx), room, cx),
            HomeKind::Weather => hub_weather_ui::on_home(today.read(cx).forecast()?, room, cx),
            HomeKind::House => hub_house_ui::on_home(room, cx),
            HomeKind::Screen => self.screen(&thing.id, room, cx),
            HomeKind::Photo => PhotoOfTheDay::framed(&self.photo, room, window, cx),
            HomeKind::Wall => self.wall.draw(room, window, cx),
            HomeKind::Day | HomeKind::Notice | HomeKind::SetUp | HomeKind::Background | HomeKind::Other => None,
        }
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

    /// Everything that somebody can do something about, one below the other.
    pub(super) fn to_do(&mut self, all: &[HomePlaced], room: Size<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let mut notices: Vec<Notice> = all.iter().filter_map(|placed| self.notice_of(placed, cx)).collect();
        let set_up: Vec<_> = all.iter().filter_map(|placed| Some((placed, SetUp::of_thing(&placed.thing)?))).collect();
        let (width, most) = (HomeTile::inside(room).width, HomeTile::rows(room));
        notices.truncate(most);
        let first = set_up.first().filter(|_| notices.is_empty()).map(|(_, set_up)| set_up.go);
        let open = cx.listener(move |this, _: &ClickEvent, window, cx| match first {
            Some(go) => go(window, cx),
            None => this.show_notices(true, window, cx),
        });
        let name = if first.is_some() { "Suggestions" } else { "Needs attention" };
        // The rest is where the bell is, and where a click on the pane leads.
        let others = self.today.read(cx).for_all_eyes().into_iter().filter(|notice| notice.weight < Weight::Danger);
        let more = tile_more(others.count().saturating_sub(notices.len())).filter(|_| notices.len() == most);
        let tile = HomeTile::new("to-do", name, open).child(tile_name(name, more, cx));
        if self.rows.take(&notices, 1) {
            self.moves = Some(Columns::go_on(|this: &mut Self| &mut this.rows, cx));
        }
        if let ([only], []) = (&*notices, &*set_up) {
            return tile.child(notice_alone(&self.today, only, cx)).into_any_element();
        }
        let left = most - notices.len();
        let rows = self.rows.draw(px(0.), |notice| notice_row(&self.today, notice, width, cx));
        let set_up = set_up.into_iter().take(left);
        let set_up: Vec<_> = set_up.map(|(placed, set_up)| self.by_hand(placed, set_up.row(cx)).h_auto()).collect();
        let rows = div().flex().flex_col().children(rows).children(set_up);
        tile.child(rows).into_any_element()
    }

    /// Whether something is on the page as well.
    fn is_on_page(&self, kind: HomeKind, cx: &App) -> bool {
        self.front.read(cx).page().is_some_and(|page| page.things.iter().any(|placed| placed.thing.kind == kind))
    }

    /// Whether what is to do has a pane of its own.
    fn has_tasks(&self, cx: &App) -> bool {
        let Some(page) = self.front.read(cx).page() else { return false };
        page.things.iter().any(|placed| self.is_tasks(placed, cx))
    }

    fn is_tasks(&self, placed: &HomePlaced, cx: &App) -> bool {
        let screen = Some(&placed.thing).filter(|thing| thing.kind == HomeKind::Screen);
        let screen = screen.and_then(|thing| Uuid::parse_str(&thing.id).ok());
        screen.is_some_and(|screen| hub_calendar_ui::has_tasks(self.today.read(cx).everybody(), screen, cx))
    }

    /// Whether a pane shows words one below the other.
    pub(super) fn is_list(&self, pane: &Pane, cx: &mut App) -> bool {
        match pane {
            Pane::ToDo(_) => true,
            Pane::One(placed) if placed.thing.kind == HomeKind::House => hub_house_ui::has_notes(cx),
            Pane::One(placed) => placed.thing.kind == HomeKind::Upcoming || self.is_tasks(placed, cx),
        }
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

    /// What there is to do on a screen that the assistant made, or else what that says in a few words.
    fn screen(&self, id: &str, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
        let screens = self.screens.read(cx);
        let (screen, known) = screens.glances().into_iter().find(|(screen, _)| screen.id.to_string() == id)?;
        let id = screen.id;
        let everybody = self.today.read(cx).everybody();
        if let Some(tasks) = hub_calendar_ui::to_do(everybody, id, &screen.name, room, cx) {
            return Some(tasks);
        }
        let icon = tile_icon(hub_screens_ui::icon(&screen.icon), px(32.), cx);
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
        let label = format!("{}. {}. {}", screen.name, known.big, known.small);
        let tile = HomeTile::new(("screen", id.as_u64_pair().1), label, open);
        let figure = tile_figure(icon, known.big.clone(), known.small.clone(), cx);
        Some(tile.child(tile_name(screen.name.clone(), None, cx)).child(figure).into_any_element())
    }
}

fn greeting(now: &ZonedDateTime, window: Pixels, cx: &App) -> impl IntoElement + use<> {
    let name = &cx.global::<Account>().me.person.name;
    let first_name = name.split_whitespace().next().unwrap_or(name);
    let greeting = match now.hour() {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        18..=23 => "Good evening",
        _ => "Hello",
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
#[derive(Clone, Copy)]
struct SetUp {
    icon: Icon,
    title: &'static str,
    words: &'static str,
    go: fn(&mut Window, &mut App),
}

impl SetUp {
    fn of(id: &str) -> Option<Self> {
        Some(match id {
            "location" => Self {
                icon: Icon::Named("map-pin"),
                title: "Set your home's location",
                words: "For weather, sunrise and holidays",
                go: locate::ask,
            },
            "family" => Self {
                icon: Icon::People,
                title: "Invite your family",
                words: "You're the only one here",
                go: |_, cx| go_to(PEOPLE.id, cx),
            },
            _ => return None,
        })
    }

    fn of_thing(thing: &HomeThing) -> Option<Self> {
        if thing.kind == HomeKind::SetUp { Self::of(&thing.id) } else { None }
    }

    fn row(self, cx: &App) -> AnyElement {
        let c = &cx.style().colors;
        tile_row(tile_icon(self.icon, px(26.), cx), self.title, self.words, c.text_secondary, None, cx)
            .id(self.title)
            .role(gpui_kit::Role::Link)
            .aria_label(format!("{}. {}", self.title, self.words))
            .h(high(TILE_ROW))
            .mx(px(-8.))
            .px(px(8.))
            .rounded(px(10.))
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                (self.go)(window, cx);
            })
            .into_any_element()
    }
}
