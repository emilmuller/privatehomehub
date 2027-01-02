//! What electricity costs today and tomorrow, and what each device used of it.

use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Hsla, KeyDownEvent, Role, SharedString, Task, Window, div, px,
    relative, rgb,
};
use hub_app::{Account, AskHub, Loaded, could_not_load, did_not_work, failure, keep, on_change_of};
use hub_client::protocol::{
    electricity::{Contract, ContractChoices, Electricity, ElectricityUse},
    house::{AUTOMATIONS_NOW, Device},
};
use hub_colors::Hue;
use hub_ui::{
    ActiveStyle, AppIcon, Button, Card, Choice, Icon, Kind, Link, Notice, PAGE_EDGE, Picked, Reachable, Scrolls,
    Segmented, Style, StyledText, Tone, details_row, progress_ring, region, wide,
};
use hub_views::house::{
    electricity::{
        DeviceUse, HomeUse, Level, Period, PriceDay, PriceHour, PriceNow, Stretch, about_contract, by_bar, is_flat,
        level_name, levels, made_of, price, price_days, price_now, today_and_tomorrow, used, used_and_cost,
    },
    heating::saved_by_price,
    whole,
};
use hub_words::money;
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{arrange::named, contract, heating, page::show_details, signs, state::House};

pub const ELECTRICITY: &str = "Electricity";
/// The name of its icon.
pub const ENERGY: &str = "energy";
const TOPIC: &str = "electricity";
/// The page does not get wider than this.
const WIDEST: f32 = 940.;
/// How high the bars of the prices can get, and those of what was used.
const PRICES: f32 = 190.;
const USED: f32 = 130.;
/// For the levels beside them.
const LEVELS: f32 = 46.;
/// Between two days.
const BETWEEN: f32 = 18.;
/// From this width on, what a price is made of stands beside it.
const ROOM_BESIDE: f32 = 620.;
/// Prices can change that often.
const QUARTER: i64 = 900;
/// How often it's counted again while somebody looks.
const AGAIN: Duration = Duration::from_secs(120);

/// What electricity costs, for everything in the app that shows it.
pub struct Prices {
    loaded: Loaded<Electricity>,
    days: Rc<Vec<PriceDay>>,
    _goes_on: Task<()>,
}

impl Prices {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let fetch = Rc::new(Loaded::fetcher(
                |this: &mut Self| &mut this.loaded,
                |session| async move {
                    let (from, until) = today_and_tomorrow(Timestamp::now(), &TimeZone::system());
                    session.electricity(from, until).await
                },
            ));
            fetch(cx);
            let again = fetch.clone();
            on_change_of(cx, vec![TOPIC.into()], move |_, cx| again(cx));
            let goes_on = cx.spawn(async move |this, cx| {
                let zone = TimeZone::system();
                let today = || zone.to_datetime(Timestamp::now()).date();
                let mut day = today();
                loop {
                    let now = Timestamp::now().as_second();
                    let wait = Duration::from_secs((QUARTER - now.rem_euclid(QUARTER)) as u64 + 1);
                    cx.background_executor().timer(wait).await;
                    let is_new = std::mem::replace(&mut day, today()) != day;
                    let goes_on = this.update(cx, |_, cx| {
                        if is_new {
                            fetch(cx);
                        }
                        cx.notify();
                    });
                    if goes_on.is_err() {
                        return;
                    }
                }
            });
            // Nobody has to sort them by hour again for every frame.
            cx.observe_self(|this, _| {
                let prices = this.loaded.ready().map(|electricity| electricity.prices.as_slice()).unwrap_or_default();
                this.days = Rc::new(price_days(prices, &TimeZone::system()));
            })
            .detach();
            Self { loaded: Loaded::Loading, days: Rc::default(), _goes_on: goes_on }
        })
    }

    pub fn contract(&self) -> Option<&Contract> {
        self.loaded.ready()?.contract.as_ref()
    }

    /// Whether there is something to see for this person. An older hub knows nothing about it.
    pub fn is_there(&self, cx: &App) -> bool {
        self.contract().is_some() || self.loaded.ready().is_some() && cx.global::<Account>().me.role.is_in_charge()
    }

    pub fn days(&self) -> Rc<Vec<PriceDay>> {
        self.days.clone()
    }

    pub fn now(&self) -> Option<PriceNow> {
        let (electricity, zone) = (self.loaded.ready()?, TimeZone::system());
        let currency = &electricity.contract.as_ref()?.currency;
        price_now(&self.days, &electricity.prices, currency, Timestamp::now(), &zone, region())
    }
}

/// What is filled with it. Somebody who can't tell green from orange can tell these.
pub fn color(level: Level, style: &Style) -> Hsla {
    let hue = match level {
        Level::Cheap => Hue::Mint,
        Level::Normal => Hue::Gray,
        Level::Expensive => Hue::Orange,
    };
    rgb(hue.fill(style.dark)).into()
}

fn dot(color: Hsla) -> Div {
    div().flex_none().size(px(8.)).rounded_full().bg(color)
}

pub struct ElectricityPage {
    prices: Entity<Prices>,
    /// With the names of the areas.
    choices: Loaded<ContractChoices>,
    /// The hour that somebody points at or has gone to with the keys.
    hour: Option<Timestamp>,
    stretch: Stretch,
    used: Loaded<ElectricityUse>,
    /// What was asked for last. An answer about another one comes too late.
    shown: Stretch,
    /// The bar and the device that somebody points at.
    bar: Option<usize>,
    device: Option<Uuid>,
    focus: FocusHandle,
    width: f32,
    _goes_on: Task<()>,
}

impl ElectricityPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let prices = Prices::of(cx);
        cx.observe(&prices, |_, _, cx| cx.notify()).detach();
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            &[TOPIC],
            |this: &mut Self| &mut this.choices,
            |session| async move { session.electricity_choices().await },
        );
        on_change_of(cx, vec![TOPIC.into()], |this: &mut Self, cx| this.count(cx));
        // The smart home may be running again.
        on_change_of(cx, vec![AUTOMATIONS_NOW.into()], |this: &mut Self, cx| {
            if this.used.ready().is_none() {
                this.count(cx);
            }
        });
        let goes_on = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGAIN).await;
                let counted = this.update(cx, |this: &mut Self, cx| {
                    if this.stretch.until > Timestamp::now() {
                        this.count(cx);
                    }
                });
                if counted.is_err() {
                    return;
                }
            }
        });
        let zone = TimeZone::system();
        let stretch = Period::Day.around(zone.to_datetime(Timestamp::now()).date(), &zone, region());
        let mut this = Self {
            prices,
            choices: Loaded::Loading,
            hour: None,
            shown: stretch.clone(),
            stretch,
            used: Loaded::Loading,
            bar: None,
            device: None,
            focus: cx.focus_handle(),
            width: WIDEST,
            _goes_on: goes_on,
        };
        this.count(cx);
        this
    }

    /// How much room there is for it.
    pub fn fits(&mut self, width: f32) {
        self.width = width;
    }

    /// What is beside the title: the price now.
    pub fn about(&self, cx: &App) -> String {
        self.prices.read(cx).now().map(|now| format!("{} per kWh", now.price)).unwrap_or_default()
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        let (session, stretch) = (Account::session(cx), self.stretch.clone());
        let (from, until, columns) = (stretch.from, stretch.until, stretch.columns());
        let answer = async move { session.electricity_use(from, until, columns).await };
        cx.ask(answer, move |this: &mut Self, answer, cx| {
            if this.stretch != stretch {
                return;
            }
            match answer {
                Ok(answer) => (this.used, this.shown) = (Loaded::Ready(answer), stretch),
                Err(error) if !matches!(this.used, Loaded::Ready(_)) || this.shown != stretch => {
                    this.used = Loaded::Failed(failure(&error, cx));
                }
                Err(_) => {}
            }
            cx.notify();
        })
        .detach();
    }

    fn go(&mut self, stretch: Stretch, cx: &mut Context<Self>) {
        if stretch != self.stretch {
            (self.stretch, self.bar) = (stretch, None);
            self.count(cx);
            cx.notify();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let days = self.prices.read(cx).days.clone();
        let hours: Vec<&PriceHour> = days.iter().flat_map(|day| &day.hours).collect();
        let now = Timestamp::now();
        let here = match self.hour {
            Some(hour) => hours.iter().position(|one| one.all.from == hour),
            None => hours.iter().position(|one| one.has(now)),
        };
        let here = here.unwrap_or_default();
        let to = match event.keystroke.key.as_str() {
            "left" => Some(here.saturating_sub(1)),
            "right" => Some((here + 1).min(hours.len().saturating_sub(1))),
            "home" => Some(0),
            "end" => hours.len().checked_sub(1),
            "escape" if self.hour.is_some() => None,
            _ => return,
        };
        cx.stop_propagation();
        self.hour = to.and_then(|to| hours.get(to)).map(|hour| hour.all.from);
        cx.notify();
    }

    /// What the home pays hour by hour.
    fn prices(&self, electricity: &Electricity, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let Some(contract) = &electricity.contract else { return Self::without_contract(cx) };
        let currency = &contract.currency;
        let (zone, now) = (TimeZone::system(), Timestamp::now());
        let today = zone.to_datetime(now).date();
        let days = self.prices.read(cx).days.clone();
        let trouble = electricity
            .problem
            .clone()
            .map(|problem| Notice::new(Tone::Caution, "Couldn't get new prices").text(problem));
        let Some(price_now) = self.prices.read(cx).now() else {
            let words = match electricity.problem {
                Some(_) => "There are no prices for today",
                None => "Loading the prices for today…",
            };
            let words = div().text_body(&style).text_color(style.colors.text_secondary).child(words);
            return Card::new().child(words).children(trouble).into_any_element();
        };
        let hours = || days.iter().flat_map(|day| &day.hours);
        let chosen = self.hour.and_then(|hour| hours().find(|one| one.all.from == hour));
        let (when, cost, level, about, span) = match chosen {
            Some(hour) => {
                let at = |moment| region().time(zone.to_datetime(moment).time());
                let day = hub_words::planned_day(zone.to_datetime(hour.all.from).date(), today);
                let (low, high) = hour.between;
                let (low, high) = (price(low, currency), price(high, currency));
                let about = if low == high { String::new() } else { format!("Changes between {low} and {high}") };
                let when = format!("{day}, {} to {}", at(hour.all.from), at(hour.all.until));
                (when, price(hour.price(), currency), hour.level, about, hour.all)
            }
            None => {
                let here = electricity.prices.iter().find(|span| span.from <= now && now < span.until);
                let here = here.copied().or_else(|| hours().find(|hour| hour.has(now)).map(|hour| hour.all));
                let Some(here) = here else { return Card::new().children(trouble).into_any_element() };
                ("Now".into(), price_now.price, price_now.level, price_now.about, here)
            }
        };
        let is_flat = is_flat(&days);
        let level = (!is_flat).then(|| {
            let name = div().text_body(&style).child(level.name());
            div().flex().items_center().gap(px(6.)).child(dot(color(level, &style))).child(name)
        });
        let hero = div()
            .flex_1()
            .min_w(px(220.))
            .child(div().text_caption(&style).child(when))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().text_title(&style).child(cost))
                    .child(div().text_caption(&style).child("per kWh"))
                    .child(div().w(px(6.)))
                    .children(level),
            )
            // It keeps its place, so that nothing moves while somebody goes from hour to hour.
            .child(div().min_h(px(20.)).text_body(&style).text_color(style.colors.text_secondary).child(
                match is_flat {
                    true => "The price is the same all day.".to_owned(),
                    false => about,
                },
            ));
        let made_of = made_of(&span, &electricity.prices, currency);
        let last = made_of.len().saturating_sub(1);
        let made_of = (!made_of.is_empty()).then(|| {
            let lines = made_of.into_iter().enumerate().map(|(index, (name, amount))| {
                let line = div().flex().justify_between().gap(px(16.)).text_caption(&style);
                let amount = div().flex_none().text_color(style.colors.text).child(amount);
                line.when(index == last && last > 0, |line| line.text_color(style.colors.text))
                    .child(name)
                    .child(amount)
            });
            let beside = width > wide(ROOM_BESIDE).as_f32();
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(lines)
                .map(|lines| if beside { lines.w(wide(230.)) } else { lines.w_full() })
        });
        let top = div().flex().flex_wrap().items_start().gap(px(16.)).child(hero).children(made_of);
        let graph = (!is_flat).then(|| self.price_bars(&days, currency, cx));
        let has_tomorrow = days.iter().any(|day| day.date > today);
        let comes = (contract.area().is_some() && !has_tomorrow && electricity.problem.is_none())
            .then(|| div().text_caption(&style).child("Prices for tomorrow are released in the afternoon"));
        let legend = (!is_flat).then(|| {
            let levels = Level::ALL.map(|level| {
                let name = div().text_caption(&style).child(level.name());
                div().flex().items_center().gap(px(6.)).child(dot(color(level, &style))).child(name)
            });
            div().flex().flex_wrap().gap(px(16.)).children(levels)
        });
        let below =
            div().flex().flex_wrap().items_center().justify_between().gap(px(12.)).children(legend).children(comes);
        Card::new().child(top).children(graph).child(below).children(trouble).into_any_element()
    }

    /// A bar for each hour, with one day beside the other.
    fn price_bars(&self, days: &[PriceDay], currency: &str, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let (zone, now) = (TimeZone::system(), Timestamp::now());
        let today = zone.to_datetime(now).date();
        let prices = || days.iter().flat_map(|day| &day.hours).map(PriceHour::price);
        let levels = levels(prices().fold(0., f64::min), prices().fold(0., f64::max));
        let (bottom, top) = (levels[0], levels[levels.len() - 1]);
        let share = move |value: f64| ((value - bottom) / (top - bottom)) as f32;
        let zero = share(0.);
        let names = days.iter().map(|day| {
            let (name, about) = day.about(today, currency);
            flexible(day.hours.len())
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(8.))
                .child(div().text_strong(&style).child(name))
                .child(div().text_caption(&style).child(about))
        });
        let bars = days.iter().map(|day| {
            let bars = day.hours.iter().map(|hour| {
                let from = hour.all.from;
                let (is_over, is_chosen) = (hour.all.until <= now, self.hour == Some(from));
                let height = (share(hour.price()) - zero).abs().max(0.008);
                let filled = color(hour.level, &style).opacity(match (is_chosen, is_over) {
                    (false, true) => 0.38,
                    _ => 1.,
                });
                let bar = div()
                    .absolute()
                    .left(px(1.))
                    .right(px(1.))
                    .h(relative(height))
                    .bottom(relative(if hour.price() < 0. { zero - height } else { zero }))
                    .rounded(px(3.))
                    .bg(filled);
                // Where the pointer is. It takes the whole height, because nobody should have to aim.
                div()
                    .id(("hour", from.as_second() as u64))
                    .relative()
                    .flex_1()
                    .h_full()
                    .when(is_chosen, |this| this.bg(c.subtle_hover))
                    .child(bar)
                    .when(hour.has(now), |this| {
                        let passed =
                            now.duration_since(from).as_secs_f32() / hour.all.until.duration_since(from).as_secs_f32();
                        let line = div().absolute().top_0().bottom_0().left(relative(passed)).w(px(1.5));
                        this.child(line.bg(c.text))
                    })
                    .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                        if *is_over {
                            this.hour = Some(from);
                        } else if this.hour == Some(from) {
                            this.hour = None;
                        }
                        cx.notify();
                    }))
            });
            flexible(day.hours.len()).h_full().flex().children(bars.collect::<Vec<_>>())
        });
        let bars: Vec<_> = bars.collect();
        let times = days.iter().map(|day| {
            let count = day.hours.len() as f32;
            let names = day.hours.iter().enumerate().filter_map(|(index, hour)| {
                let at = zone.to_datetime(hour.all.from).time().hour();
                let name = || region().hour(at);
                (at % 6 == 0).then(|| {
                    div()
                        .absolute()
                        .left(relative(index as f32 / count))
                        .whitespace_nowrap()
                        .text_fine(&style)
                        .child(name())
                })
            });
            flexible(day.hours.len()).relative().h(px(16.)).children(names)
        });
        let graph = div()
            .id("prices")
            .role(Role::Image)
            .aria_label("Price of electricity for each hour")
            .track_focus(&self.focus)
            .relative()
            .reachable(cx)
            .on_key_down(cx.listener(Self::on_key))
            .h(px(PRICES))
            .mr(px(LEVELS))
            .children(lines(&levels, PRICES, &style))
            .child(div().absolute().inset_0().flex().gap(px(BETWEEN)).children(bars));
        let row = || div().flex().gap(px(BETWEEN)).mr(px(LEVELS));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(6.))
            .child(row().children(names))
            .child(graph)
            .child(row().children(times))
            .into_any_element()
    }

    /// Before somebody has said what the home pays.
    fn without_contract(cx: &App) -> AnyElement {
        let style = cx.style();
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let words = match is_in_charge {
            true => {
                "See what electricity costs each hour and what each device costs you. Automations can then run the \
                 washing machine, the water heater or the car when it's cheap."
            }
            false => "An administrator can enter what your home pays for electricity.",
        };
        let words = div()
            .flex_1()
            .min_w(px(220.))
            .child(div().text_strong(&style).child("Add your electricity price"))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words));
        let add = is_in_charge.then(|| {
            Button::new("add-price", "Add price").primary().on_click(|_, window, cx| contract::open(None, window, cx))
        });
        let row = div().flex().flex_wrap().items_center().gap(px(16.));
        let row = row.child(AppIcon::new(Icon::Named(ENERGY), px(44.))).child(words).children(add);
        Card::new().child(row).into_any_element()
    }

    /// What was used, by hour or day and by device.
    fn usage(&self, currency: Option<&str>, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (zone, now) = (TimeZone::system(), Timestamp::now());
        let today = zone.to_datetime(now).date();
        let periods = Segmented::of(
            "period",
            Period::ALL.map(|period| SharedString::from(period.name())).into(),
            Period::ALL.iter().position(|period| *period == self.stretch.period).unwrap_or_default(),
            {
                let this = cx.entity();
                move |index, _, cx| {
                    let Some(period) = Period::ALL.get(index) else { return };
                    this.update(cx, |this, cx| {
                        let zone = TimeZone::system();
                        // The part of it that somebody looked at, or the one that is now.
                        let today = zone.to_datetime(Timestamp::now()).date();
                        let has_now = this.stretch.from <= Timestamp::now() && Timestamp::now() < this.stretch.until;
                        let day = if has_now { today } else { this.stretch.first };
                        this.go(period.around(day, &zone, region()), cx);
                    });
                }
            },
        );
        let step = |id: &'static str, icon: Icon, words: &'static str, by: i64, cx: &mut Context<Self>| {
            let to = self.stretch.moved(by, &zone, region());
            Button::icon_only(id, icon, words)
                .kind(Kind::Subtle)
                .disabled(to.from > now)
                .on_click(cx.listener(move |this, _, _, cx| this.go(to.clone(), cx)))
        };
        let (back, on) = match self.stretch.period {
            Period::Day => ("Previous day", "Next day"),
            Period::Week => ("Previous week", "Next week"),
            Period::Month => ("Previous month", "Next month"),
        };
        let steps = div().flex().items_center().child(step("earlier", Icon::ChevronLeft, back, -1, cx)).child(step(
            "later",
            Icon::ChevronRight,
            on,
            1,
            cx,
        ));
        let heading = |sums: String, about: String| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .child(div().text_caption(&style).child(about))
                        .child(div().text_title(&style).child(sums)),
                )
                .child(steps)
                .child(periods)
        };
        // What was there before stays until the new answer comes, so that nothing below jumps.
        let waits = self.shown != self.stretch;
        let stretch = if self.used.ready().is_some() { &self.shown } else { &self.stretch };
        let name = stretch.name(today);
        let all = match &self.used {
            Loaded::Ready(all) => by_bar(all, stretch),
            Loaded::Failed(words) => {
                let trouble = could_not_load("Couldn't load what your devices used", words.clone());
                return Card::new().child(heading(" ".into(), name)).child(trouble).into_any_element();
            }
            Loaded::Loading => {
                let waits = div().h(px(USED + 60.)).flex().items_center().justify_center();
                let waits = waits.child(progress_ring("counting", px(24.), cx));
                return Card::new().child(heading(" ".into(), name)).child(waits).into_any_element();
            }
        };
        let devices = House::of(cx).read(cx).devices().unwrap_or_default();
        if all.is_empty() {
            let words = match stretch.until > now {
                true => {
                    "No device has reported any use yet. Smart plugs, heat pumps and appliances that measure their own use are listed here."
                }
                false => "No device reported any use in this time.",
            };
            let words = div().text_body(&style).text_color(style.colors.text_secondary).child(words);
            let meter = self.meter(&devices, cx);
            return Card::new().child(heading(used(0.), name)).child(words).children(meter).into_any_element();
        }
        let chosen = self.device.and_then(|id| all.get(id));
        let bars = stretch.bars.len() - 1;
        let (sums, about) = match (self.bar.filter(|bar| *bar < bars), chosen) {
            (Some(bar), _) => (all.of_bar(bar), format!("{name}, {}", stretch.of_bar(bar, &zone, region()))),
            (None, Some(device)) => {
                let named = whole(&devices, device.device).map(|device| device.name.clone());
                let named = named.unwrap_or_else(|| named_otherwise(device.device).into());
                ((device.used, device.cost), format!("{name}, {named}"))
            }
            (None, None) => (all.sum(), name.clone()),
        };
        let about = match stretch.period {
            Period::Day => about,
            // `January 2027, Monday 4 January` says it twice.
            _ => match self.bar.filter(|bar| *bar < bars) {
                Some(bar) => stretch.of_bar(bar, &zone, region()),
                None => about,
            },
        };
        let heading = heading(used_and_cost(sums, currency), about);
        let graph = self.used_bars(&all, chosen, width, cx);
        let most = all.devices.iter().chain(&all.rest).map(|one| one.used).fold(0., f64::max);
        let rows = all.devices.iter().chain(&all.rest);
        let rows = rows.map(|one| self.row(one, &devices, most, currency, width, cx)).collect::<Vec<_>>();
        let note = (all.home.is_none()).then(|| {
            div().text_caption(&style).child(
                "Only devices that measure their use are included, so your home used more than this. Right after a change, it can take a few minutes until it's counted.",
            )
        });
        let rows = div().flex().flex_col().mx(px(-8.)).children(rows);
        let meter = self.meter(&devices, cx);
        let below = div().flex().flex_col().gap(px(12.)).when(waits, |below| below.opacity(0.5));
        let below = below.child(graph).child(rows).children(note).children(meter);
        Card::new().child(heading).child(below).into_any_element()
    }

    /// Which device measures all of it. Without one, nobody knows what everything else uses, and a meter for the whole home
    /// would count twice.
    fn meter(&self, devices: &[Device], cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let known = self.used.ready()?;
        if !cx.global::<Account>().me.role.is_in_charge() {
            return None;
        }
        let ids: Vec<Uuid> = known.home.iter().chain(&known.devices).map(|one| one.device).collect();
        let (ids, names): (Vec<Uuid>, Vec<Picked>) = ids
            .into_iter()
            .filter_map(|id| {
                let device = whole(devices, id)?;
                let name = Picked::from(device.name.clone());
                Some((
                    id,
                    match &device.room {
                        Some(room) => name.note(room.clone()),
                        None => name,
                    },
                ))
            })
            .unzip();
        let chosen = known.home.as_ref().and_then(|home| ids.iter().position(|id| *id == home.device));
        if ids.is_empty() {
            return None;
        }
        let options = [Picked::from("None")].into_iter().chain(names).collect();
        let pick = {
            let this = cx.entity();
            move |index: usize, _: &mut Window, cx: &mut App| {
                let device = index.checked_sub(1).and_then(|index| ids.get(index)).copied();
                this.update(cx, |_, cx| {
                    let session = Account::session(cx);
                    let saved = async move { session.set_home_meter(device).await };
                    cx.ask(saved, |this: &mut Self, answer, cx| match answer {
                        Ok(()) => this.count(cx),
                        Err(error) => did_not_work("Couldn't change the meter.", &error, cx),
                    })
                    .detach();
                });
            }
        };
        let about = match chosen {
            Some(_) => "The total comes from this device. “Everything else” is what your other devices don't measure.",
            None => {
                "Select the device that measures all electricity at home, if you have one. Then you also see what everything else uses."
            }
        };
        let words = div()
            .flex_1()
            .min_w(px(220.))
            .child(div().text_body(&style).child("Meter for the whole home"))
            .child(div().text_caption(&style).child(about));
        let choice = Choice::new("meter", options, Some(chosen.map_or(0, |at| at + 1))).on_pick(pick);
        let row = div().flex().flex_wrap().items_center().gap(px(16.)).pt(px(12.));
        let row = row.border_t_1().border_color(style.colors.divider).child(words).child(choice);
        Some(row.into_any_element())
    }

    fn used_bars(&self, all: &HomeUse, chosen: Option<&DeviceUse>, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let (zone, stretch) = (TimeZone::system(), &self.shown);
        let count = stretch.bars.len() - 1;
        let sums: Vec<f64> = (0..count).map(|bar| all.of_bar(bar).0).collect();
        let levels = levels(0., sums.iter().copied().fold(0., f64::max));
        let top = levels[levels.len() - 1];
        let fill: Hsla = rgb(Hue::Yellow.fill(style.dark)).into();
        let bars = sums.iter().enumerate().map(|(bar, sum)| {
            let share = |amount: f64| relative((amount / top) as f32);
            let is_here = self.bar == Some(bar);
            let block = |amount: f64, fill: Hsla| {
                div().absolute().bottom_0().left(px(1.)).right(px(1.)).h(share(amount)).rounded_t(px(3.)).bg(fill)
            };
            let of_chosen = chosen.map(|device| device.bars[bar].0);
            div()
                .id(("bar", bar))
                .relative()
                .flex_1()
                .h_full()
                .when(is_here, |this| this.bg(c.subtle_hover))
                .when(*sum > 0., |this| this.child(block(*sum, fill.opacity(if chosen.is_some() { 0.3 } else { 1. }))))
                .children(of_chosen.filter(|of| *of > 0.).map(|of| block(of, fill)))
                .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                    if *is_over {
                        this.bar = Some(bar);
                    } else if this.bar == Some(bar) {
                        this.bar = None;
                    }
                    cx.notify();
                }))
        });
        let bars: Vec<_> = bars.collect();
        let is_narrow = width < wide(ROOM_BESIDE).as_f32();
        let every = match stretch.period {
            Period::Day => 6,
            Period::Week => 1,
            Period::Month if is_narrow => 5,
            Period::Month => 2,
        };
        let names = (0..count).filter(|bar| bar % every == 0).map(|bar| {
            let name = div().absolute().left(relative(bar as f32 / count as f32)).whitespace_nowrap().text_fine(&style);
            // A day has its name in its middle, and an hour where it begins.
            let name = match stretch.period {
                Period::Day => name,
                _ => name.w(relative(1. / count as f32)).text_center(),
            };
            name.child(stretch.below_bar(bar, &zone, region()))
        });
        let graph = div()
            .id("used")
            .role(Role::Image)
            .aria_label("Electricity that was used")
            .relative()
            .h(px(USED))
            .mr(px(LEVELS))
            .children(lines(&levels, USED, &style))
            .child(div().absolute().inset_0().flex().children(bars));
        let names = div().relative().h(px(16.)).mr(px(LEVELS)).children(names);
        div().flex().flex_col().gap(px(8.)).pt(px(8.)).child(graph).child(names).into_any_element()
    }

    /// One device, with how much that is beside the others.
    fn row(
        &self,
        one: &DeviceUse,
        devices: &[Device],
        most: f64,
        currency: Option<&str>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let id = one.device;
        // People know the lamp, and not the plug that it's on.
        let device = whole(devices, id).cloned();
        let (name, room) = match &device {
            Some(device) => (device.name.clone(), device.room.clone().unwrap_or_default()),
            None => (named_otherwise(id).to_owned(), String::new()),
        };
        let icon = device.as_ref().map_or(Icon::Named("plug"), signs::icon);
        let share = (one.used / most.max(f64::EPSILON)) as f32;
        let fill = if id == HomeUse::REST { Hue::Gray } else { Hue::Yellow };
        let fill: Hsla = rgb(fill.fill(style.dark)).into();
        let track = div()
            .flex_1()
            .h(px(8.))
            .rounded_full()
            .bg(c.subtle_hover)
            .child(div().h_full().w(relative(share.max(0.012))).rounded_full().bg(fill));
        let number =
            |words: String, width: f32| div().flex_none().w(wide(width)).text_right().text_body(&style).child(words);
        let cost = one.cost.zip(currency).map(|(cost, currency)| money(cost, currency));
        let cost = currency.map(|_| number(cost.unwrap_or_else(|| "–".into()), 86.));
        let has_bar = width > wide(560.).as_f32();
        let words = div()
            .min_w_0()
            .map(|this| if has_bar { this.w(wide(200.)).flex_none() } else { this.flex_1() })
            .child(div().truncate().text_body(&style).child(name.clone()))
            .when(!room.is_empty(), |this| this.child(div().truncate().text_caption(&style).child(room)));
        div()
            .id(("used-by", id.as_u128() as u64))
            .role(Role::Button)
            .aria_label(format!("{name}, {}", used_and_cost((one.used, one.cost), currency)))
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(46.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(8.))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .child(icon.size(px(20.)).flex_none().text_color(c.text_secondary))
            .child(words)
            .when(has_bar, |this| this.child(track))
            .child(number(used(one.used), 78.))
            .children(cost)
            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                if *is_over {
                    this.device = Some(id);
                } else if this.device == Some(id) {
                    this.device = None;
                }
                cx.notify();
            }))
            .on_click(move |_, _, cx| {
                if let Some(device) = &device {
                    show_details(device, cx);
                }
            })
            .into_any_element()
    }

    /// What the home pays, who says what it costs on the market, and the way to change it.
    fn contract(&self, electricity: &Electricity, contract: &Contract, cx: &App) -> AnyElement {
        let style = cx.style();
        let areas = self.choices.ready().map(|choices| choices.areas.as_slice()).unwrap_or_default();
        let lines = about_contract(contract, areas, region());
        let lines = lines.into_iter().map(|(name, words)| {
            let words = div().flex().flex_col().children(words.into_iter().map(|words| div().child(words)));
            details_row(name, words, &style).into_any_element()
        });
        let source = electricity.source.clone().map(|source| {
            let address = source.address;
            let link = Link::new("source", source.name, move |_, _, cx| cx.open_url(&address));
            details_row("Source of prices", div().flex().mt(px(-2.)).child(link.in_text()), &style).into_any_element()
        });
        let change = cx.global::<Account>().me.role.is_in_charge().then(|| {
            let contract = contract.clone();
            Button::new("change-price", "Change").on_click(move |_, window, cx| {
                contract::open(Some(contract.clone()), window, cx);
            })
        });
        let title = div()
            .flex()
            .items_center()
            .child(div().flex_1().text_strong(&style).child("What you pay per kWh, including taxes"));
        Card::new().child(title.children(change)).children(lines).children(source).into_any_element()
    }

    /// Which rooms are heated less while electricity is expensive. Nothing where its price is always the same, or where
    /// nobody has chosen that and this person can't.
    fn rooms(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let prices = self.prices.read(cx);
        if prices.contract().is_none() || is_flat(&prices.days()) {
            return None;
        }
        let can_change = heating::may_set(cx);
        let house = House::of(cx).read(cx);
        let layout = house.layout();
        // Those with an automation of their own say there what they do.
        let heated = house.heated().iter().filter_map(|heating| Some((heating.room, heating.setup.as_ref()?)));
        let heated = heated.filter_map(|(id, setup)| {
            let words = saved_by_price(setup.save_when_expensive, region());
            Some((id, layout.full_name(layout.room(id)?), words, setup.save_when_expensive.is_some()))
        });
        let mut heated: Vec<_> = heated.filter(|(.., saves)| can_change || *saves).collect();
        if heated.is_empty() {
            return None;
        }
        heated.sort_by_cached_key(|(_, name, ..)| name.to_lowercase());
        let rows = heated.into_iter().map(|(id, name, words, _)| {
            let change = can_change.then(|| {
                Button::new(named("saves", id), "Change")
                    .explained(format!("Heating and cooling in {name}"))
                    .on_click(move |_, window, cx| heating::open(id, None, window, cx))
            });
            let words = div()
                .flex_1()
                .min_w_0()
                .child(div().text_body(&style).child(name.clone()))
                .child(div().text_caption(&style).child(words));
            let row = div().flex().items_center().gap(px(16.)).pt(px(12.));
            row.border_t_1().border_color(style.colors.divider).child(words).children(change)
        });
        let title = div().text_strong(&style).child("Rooms while electricity is expensive");
        Some(Card::new().child(title).children(rows).into_any_element())
    }
}

/// What has no name of its own.
fn named_otherwise(id: Uuid) -> &'static str {
    if id == HomeUse::REST { "Everything else" } else { "Removed device" }
}

/// As wide as that many parts beside others.
fn flexible(parts: usize) -> Div {
    div().min_w_0().flex_basis(px(0.)).flex_shrink_1().flex_grow(parts as f32)
}

/// A line for each level, with its name on the right.
fn lines(levels: &[f64], high: f32, style: &Style) -> Vec<Div> {
    const TALL: f32 = 14.;
    let (bottom, top) = (levels[0], levels[levels.len() - 1]);
    let lines = levels.iter().map(|level| {
        let up = high * (1. - ((level - bottom) / (top - bottom)) as f32);
        let strong = if *level == 0. { 0.16 } else { 0.06 };
        let line = div().absolute().left_0().right_0().top(px(up)).h(px(1.)).bg(style.colors.divider.opacity(strong));
        let name =
            div().absolute().left(relative(1.)).ml(px(10.)).top(px(up - TALL / 2.)).h(px(TALL)).flex().items_center();
        div().child(line).child(name.whitespace_nowrap().text_fine(style).child(level_name(*level, levels)))
    });
    lines.collect()
}

impl Render for ElectricityPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = (self.width - 2. * PAGE_EDGE.as_f32()).min(WIDEST);
        let prices = self.prices.read(cx).loaded.clone();
        let content = prices.show(cx, |_| div().into_any_element());
        let content = match &prices {
            Loaded::Ready(electricity) => {
                let currency = electricity.contract.as_ref().map(|contract| contract.currency.as_str());
                let prices = self.prices(electricity, width, cx);
                let used = self.usage(currency, width, cx);
                let pays = electricity.contract.as_ref().map(|contract| self.contract(electricity, contract, cx));
                let rooms = self.rooms(cx);
                let content = div().flex().flex_col().gap(px(18.)).child(prices).child(used).children(rooms);
                let content = content.children(pays);
                content.into_any_element()
            }
            _ => content,
        };
        let content = div().w_full().max_w(px(WIDEST)).mx_auto().child(content);
        div().id("electricity").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(32.)).child(content)
    }
}
