//! Everybody's day, hour by hour: a row for each of them, under the light and the weather of the day. The calendar has it
//! as a view, and Home shows the same.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, Div, Entity, FontWeight, Hsla, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Stateful, Window, black, div, point, px, relative, white,
};
use hub_app::{Account, weather_icon};
use hub_client::protocol::{
    Person,
    calendar::{Look, Occurrence},
    weather::Forecast,
};
use hub_ui::{
    ActiveStyle, Avatar, Icon, LEAST_FACE, Picture, Reachable as _, StyledText, Tick, daylight::Daylight, high, pt,
    region,
};
use hub_views::{
    calendar::{ahead::done, plans::Plan},
    hours::{Place, Scale, Side, Words, arrange, hour_on, span},
};
use jiff::{
    ZonedDateTime,
    civil::{Date, Time},
    tz::TimeZone,
};
use uuid::Uuid;

use crate::{Everybody, Tint, open_event, when};

/// One line of things that are on, and what is drawn of it.
fn lane() -> f32 {
    high(32.).into()
}

fn bar_high() -> f32 {
    high(27.).into()
}

/// Narrower than this, a day is a list: hours side by side would be too narrow to say anything.
pub const LEAST: f32 = 620.;
/// The hours are written so far apart, or further.
fn apart() -> f32 {
    pt(74.).into()
}

/// The light, and where it is below the top.
const LIGHT: f32 = 5.;

/// So high is the row of somebody at least.
pub fn row_high() -> f32 {
    lane() + 12.
}

type OnOpen = Rc<dyn Fn(&Occurrence, &mut Window, &mut App)>;
type OnMenu = Rc<dyn Fn(&Occurrence, Point<Pixels>, &mut Window, &mut App)>;
type OnTick = Rc<dyn Fn(&Occurrence, &mut App)>;
type OnAdd = Rc<dyn Fn(Option<Uuid>, u8, &mut Window, &mut App)>;

/// What a press does. The calendar and Home each have their own way.
#[derive(Clone)]
pub struct Hands {
    pub open: OnOpen,
    /// For the right button.
    pub menu: Option<OnMenu>,
    pub tick: OnTick,
    /// Plans something for this person at an hour that is free, or for everyone.
    pub add: Option<OnAdd>,
}

impl Hands {
    /// To look at, and to tick things off.
    pub fn of(everybody: &Entity<Everybody>) -> Self {
        let everybody = everybody.clone();
        Self {
            open: Rc::new(|it, window, cx| open_event(it.clone(), window, cx)),
            menu: None,
            tick: Rc::new(move |task, cx| everybody.update(cx, |everybody, cx| everybody.tick(task, cx))),
            add: None,
        }
    }
}

pub struct Board<'a> {
    pub hands: Hands,
    pub day: Date,
    pub now: &'a ZonedDateTime,
    pub people: &'a [Person],
    pub plans: &'a [Plan],
    pub forecast: Option<&'a Forecast>,
    pub light: Rc<Daylight>,
    pub width: f32,
    /// How high the row of somebody is, or more if there is more in it. Not less than [`ROW`].
    pub row: f32,
}

/// Whose row it is. What does not say whose time it takes is for everybody.
type Whose<'a> = Option<&'a Person>;

impl<'a> Board<'a> {
    pub fn draw(&self, cx: &App) -> AnyElement {
        if self.width < LEAST { self.list(cx) } else { self.hours(cx) }
    }

    fn zone(&self) -> &TimeZone {
        self.now.time_zone()
    }

    fn plans(&self) -> impl Iterator<Item = (usize, &'a Plan)> + use<'a> {
        self.plans.iter().enumerate().filter(|(_, plan)| !plan.is_mark)
    }

    fn rows(&self) -> Vec<(Whose<'a>, Vec<(usize, &'a Plan)>)> {
        let of = |whose: Whose| {
            let is_theirs = |plan: &Plan| match whose {
                Some(person) => plan.whose.contains(&person.id),
                None => plan.whose.is_empty(),
            };
            self.plans().filter(|(_, plan)| is_theirs(plan)).collect::<Vec<_>>()
        };
        // Whoever can plan something can also do that for everyone.
        let everybody = Some((None, of(None))).filter(|(_, plans)| self.hands.add.is_some() || !plans.is_empty());
        everybody.into_iter().chain(self.people.iter().map(|person| (Some(person), of(Some(person))))).collect()
    }

    // Hour by hour

    fn hours(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let names = if self.width < 860. { 118. } else { 136. };
        let zone = self.zone();
        let is_today = self.day == self.now.date();
        let now = hour_on(self.day, self.now.timestamp(), zone);
        let lasts = |(from, until): &(f32, f32)| until - from < 24.;
        let spans = self.plans().filter(|(_, plan)| plan.occurrence.look == Look::Event);
        let spans = spans.map(|(_, plan)| span(self.day, &plan.occurrence, zone)).filter(lasts);
        let scale = Scale::around(spans.chain(is_today.then_some((now, now))), self.width - names);

        let rows = self.rows();
        let rows = rows.iter().enumerate().map(|(index, (whose, plans))| {
            div()
                .relative()
                .flex()
                .items_center()
                .min_h(px(self.row))
                .py(px(6.))
                .when(index > 0, |this| this.border_t_1().border_color(c.divider))
                .children(self.free(index, *whose, plans, scale, names, cx))
                .child(div().flex_none().w(px(names)).pr(px(12.)).child(name(*whose, cx)))
                .child(self.track(plans, scale, cx))
        });
        let rows: Vec<_> = rows.collect();

        let (head, down) = self.head(scale, cx);
        let step = step(scale);
        let lines = (scale.first..=scale.last).filter(|hour| (hour - scale.first).is_multiple_of(step)).map(|hour| {
            let x = names + scale.x(f32::from(hour));
            div().absolute().left(px(x)).top(px(down + 28.)).bottom_0().w(px(1.)).bg(c.divider.opacity(0.6))
        });
        let mark = is_today.then(|| {
            let x = names + scale.x(now);
            // Behind what is on, so that it never crosses out a word.
            div().absolute().left(px(x - 0.5)).top(px(down)).bottom_0().w(px(1.)).bg(c.today)
        });
        div()
            .relative()
            .w(px(self.width))
            .children(lines)
            .children(mark)
            .child(div().relative().pl(px(names)).pb(px(6.)).child(head))
            .child(div().relative().flex().flex_col().children(rows))
            .into_any_element()
    }

    /// The hours of a row, each to press where nothing is on. What is on lies over them.
    fn free(
        &self,
        row: usize,
        whose: Whose,
        plans: &[(usize, &Plan)],
        scale: Scale,
        names: f32,
        cx: &App,
    ) -> Vec<Stateful<Div>> {
        let Some(add) = &self.hands.add else { return Vec::new() };
        let style = cx.style();
        let person = whose.map(|person| person.id);
        let hours = (scale.first..scale.last).map(|hour| {
            let add = add.clone();
            let group = SharedString::from(format!("free-{row}-{hour}"));
            let (from, until) = (f32::from(hour), f32::from(hour) + 1.);
            let is_free = plans.iter().all(|(_, plan)| {
                let (starts, ends) = span(self.day, &plan.occurrence, self.zone());
                is_all_day_task(plan, self.day, self.zone()) || ends <= from || starts >= until
            });
            let plus = Icon::Add.size(px(16.)).text_color(style.colors.text_tertiary);
            let plus = div().opacity(0.).group_hover(group.clone(), |this| this.opacity(1.)).child(plus);
            div()
                .id(("free", row * 24 + usize::from(hour)))
                .group(group)
                .flex()
                .items_center()
                .justify_center()
                .when(is_free, |this| this.child(plus))
                .absolute()
                .top(px(3.))
                .bottom(px(3.))
                .left(px(names + scale.x(f32::from(hour))))
                .w(px(scale.hour()))
                .rounded(px(7.))
                .hover(|this| this.bg(style.colors.subtle_hover))
                .announced(format!(
                    "New event at {}",
                    region().time(Time::constant(i8::try_from(hour).unwrap_or(0), 0, 0, 0))
                ))
                .on_click(move |_, window, cx| add(person, hour, window, cx))
        });
        hours.collect()
    }

    /// The weather, the light and the hours, and how far down the light is.
    fn head(&self, scale: Scale, cx: &App) -> (Div, f32) {
        let style = cx.style();
        let c = &style.colors;
        let step = step(scale);
        let zone = self.zone();
        let hours = (scale.first..=scale.last).filter(|hour| (hour - scale.first).is_multiple_of(step));
        let hours: Vec<u8> = hours.collect();
        let at = |hour: u8| {
            let hour = i8::try_from(hour).unwrap_or(0);
            let there = self.day.at(hour.min(23), if hour == 24 { 59 } else { 0 }, 0, 0);
            self.forecast?.at(zone.to_timestamp(there).ok()?)
        };
        let skies: Vec<_> = hours.iter().map(|hour| at(*hour)).collect();
        let has_weather = skies.iter().any(Option::is_some);
        let cell = |hour: u8, words: AnyElement| {
            // The first and the last one stay within the edges.
            let middle = scale.x(f32::from(hour)).clamp(18., scale.width - 18.);
            div().absolute().left(px(middle - 32.)).w(px(64.)).flex().justify_center().child(words)
        };
        let weather = hours.iter().zip(&skies).filter_map(|(hour, sky)| {
            let sky = sky.as_ref()?;
            let words = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(weather_icon(sky.sky, sky.night).size(px(22.)).painted())
                .child(div().text_caption(&style).child(region().temperature(sky.temperature)));
            Some(cell(*hour, words.into_any_element()))
        });
        let weather = has_weather.then(|| div().relative().h(px(30.)).children(weather));
        let down = if has_weather { 30. } else { 6. };
        let is_today = self.day == self.now.date();
        let now = scale.x(hour_on(self.day, self.now.timestamp(), zone)) / scale.width;
        let names = hours.iter().map(|hour| {
            let time = jiff::civil::Time::new(i8::try_from(*hour % 24).unwrap_or(0), 0, 0, 0).unwrap_or_default();
            let words = div().text_caption(&style).text_color(c.text_tertiary).child(region().time(time));
            cell(*hour, words.into_any_element())
        });
        let head = div()
            .relative()
            .w(px(scale.width))
            .children(weather)
            .when(!has_weather, |this| this.pt(px(6.)))
            .child(
                div()
                    .relative()
                    .h(px(LIGHT))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_full()
                            .overflow_hidden()
                            .child(self.light.band(usize::from(scale.first)..usize::from(scale.last), style.dark)),
                    )
                    .when(is_today, |this| this.child(knob(now, px(LIGHT / 2.), c.today))),
            )
            .child(div().relative().mt(px(6.)).h(px(16.)).children(names));
        (head, down)
    }

    /// What is on for somebody, and under it what they have to do that day.
    fn track(&self, plans: &[(usize, &'a Plan)], scale: Scale, cx: &App) -> Div {
        let style = cx.style();
        let (tasks, bars): (Vec<_>, Vec<_>) =
            plans.iter().partition(|(_, plan)| is_all_day_task(plan, self.day, self.zone()));
        let things: Vec<_> = bars
            .iter()
            .map(|(_, plan)| {
                (span(self.day, &plan.occurrence, self.zone()), words_of(plan, self.time(plan).as_deref()))
            })
            .collect();
        let (places, lanes) = arrange(&things, scale);
        let drawn = bars.iter().zip(places).map(|((index, plan), place)| self.bar(*index, plan, place, cx));
        let is_empty = plans.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(scale.width))
            .when(is_empty && self.hands.add.is_none(), |this| {
                this.child(div().text_body(&style).text_color(style.colors.text_tertiary).child("No events"))
            })
            .when(lanes > 0, |this| {
                this.child(div().relative().h(px(lane() * lanes as f32 - (lane() - bar_high()))).children(drawn))
            })
            .when(!tasks.is_empty(), |this| {
                let tasks = tasks.iter().map(|(index, plan)| self.task(*index, plan, cx));
                let room = if lanes > 0 { px(5.) } else { px(0.) };
                this.child(div().flex().flex_wrap().gap(px(6.)).pt(room).children(tasks))
            })
    }

    /// When it begins, if it begins on this day.
    fn time(&self, plan: &Plan) -> Option<String> {
        let (from, until) = span(self.day, &plan.occurrence, self.zone());
        (from > 0. || until < 24.).then(|| region().time(self.zone().to_datetime(plan.occurrence.starts_at).time()))
    }

    /// Whatever stands for something that is on. A press opens it.
    fn thing(&self, id: (&'static str, usize), plan: &Plan, cx: &App) -> Stateful<Div> {
        let (open, shown) = (self.hands.open.clone(), plan.occurrence.clone());
        let menu = self.hands.menu.clone().map(|menu| (menu, plan.occurrence.clone()));
        let name = match self.time(plan) {
            Some(time) => format!("{}, {time}", plan.title),
            None => plan.title.clone(),
        };
        div().id(id).occlude().as_button(name, cx).on_click(move |_, window, cx| open(&shown, window, cx)).when_some(
            menu,
            |this, (menu, shown)| {
                this.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    menu(&shown, event.position, window, cx);
                })
            },
        )
    }

    fn bar(&self, index: usize, plan: &Plan, place: Place, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        let is_over = plan.occurrence.ends_at <= self.now.timestamp();
        let tint = Tint::of(&plan.color, &style);
        let tint = if is_over { tint.faded(&style) } else { tint };
        let words = |color| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .min_w_0()
                .letters(style.metrics.caption)
                .text_color(color)
                .children(plan.icon.as_ref().map(|icon| Picture::new(icon).size(px(15.))))
                .children(
                    self.time(plan).filter(|_| place.has_time).map(|time| div().flex_none().opacity(0.72).child(time)),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(SharedString::from(plan.title.clone())),
                )
        };
        // Like an event in the week: a quiet ground, and a thin line in its color that keeps away from the edge.
        let line = div().absolute().left(px(3.)).top(px(3.)).bottom(px(3.)).w(px(2.)).rounded(px(1.)).bg(tint.plain);
        let bar = div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .w(px(place.width))
            .h_full()
            .rounded(px(4.))
            .overflow_hidden()
            .bg(tint.soft)
            .group_hover("plan", move |this| this.bg(tint.soft_hover))
            .child(line)
            .when(place.words == Side::Within, |this| this.pl(px(9.)).pr(px(6.)).child(words(tint.text)));
        let beside = |after: bool| {
            let color = if is_over { c.text_tertiary } else { c.text };
            div().flex().flex_none().w(px(place.room)).when(!after, |this| this.justify_end()).child(words(color))
        };
        let left = if place.words == Side::Before { place.left - place.room - 4. } else { place.left };
        self.thing(("plan", index), plan, cx)
            .group("plan")
            .absolute()
            .left(px(left))
            .top(px(lane() * place.lane as f32))
            .h(px(bar_high()))
            .flex()
            .gap(px(4.))
            .tooltip(about(plan))
            .when(place.words == Side::Before, |this| this.child(beside(false)))
            .child(bar)
            .when(place.words == Side::After, |this| this.child(beside(true)))
    }

    /// Something to do, with a circle that ticks it off.
    fn task(&self, index: usize, plan: &Plan, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        let is_done = done(&plan.occurrence) == Some(true);
        self.thing(("task", index), plan, cx)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(bar_high() - 3.))
            .pl(px(6.))
            .pr(px(9.))
            .rounded_full()
            .border_1()
            .border_color(c.divider)
            .letters(style.metrics.caption)
            .text_color(if is_done { c.text_tertiary } else { c.text })
            .hover(|this| this.bg(c.subtle_hover))
            .child(self.circle(index, plan, is_done, cx))
            .child(div().when(is_done, |this| this.line_through()).child(SharedString::from(plan.title.clone())))
    }

    /// Ticks something off, or brings it back.
    fn circle(&self, index: usize, plan: &Plan, is_done: bool, cx: &App) -> Tick {
        let tint = Tint::of(&plan.color, &cx.style());
        let (tick, ticked) = (self.hands.tick.clone(), plan.occurrence.clone());
        Tick::new(("tick", index), if is_done { "Mark as not done" } else { "Mark as done" }, is_done)
            .size(px(14.))
            .color(tint.plain, tint.on_plain)
            .on_change(move |_, _, cx| tick(&ticked, cx))
    }

    // One after the other

    fn list(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mut plans: Vec<_> = self.plans().collect();
        // What lasts all day comes first, and what is only to do comes last.
        plans.sort_by_key(|(_, plan)| {
            (is_all_day_task(plan, self.day, self.zone()), self.time(plan).is_some(), plan.occurrence.starts_at)
        });
        let is_empty = plans.is_empty();
        let faces = |plan: &Plan| {
            let people = plan.whose.iter().filter_map(|id| self.people.iter().find(|person| person.id == *id));
            let faces: Vec<_> =
                people.take(4).map(|person| Avatar::new(person.name.clone()).of(person.id).size(LEAST_FACE)).collect();
            // It is for everyone when it is nobody's in particular.
            let everyone = faces.is_empty().then(|| Icon::People.size(LEAST_FACE).painted());
            div().flex().flex_none().gap(px(3.)).children(faces).children(everyone)
        };
        let lines = plans.into_iter().map(|(index, plan)| {
            let is_over = plan.occurrence.ends_at <= self.now.timestamp();
            let tint = Tint::of(&plan.color, &style);
            let is_done = done(&plan.occurrence);
            let bar = div().w(px(4.)).h(px(20.)).rounded_full().bg(tint.plain);
            let sign = match is_done {
                Some(is_done) => self.circle(index, plan, is_done, cx).into_any_element(),
                None => bar.into_any_element(),
            };
            let time = match is_done {
                Some(_) if self.time(plan).is_none() => "Tasks".into(),
                _ => self.time(plan).unwrap_or_else(|| "All day".into()),
            };
            self.thing(("line", index), plan, cx)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(7.))
                .mx(px(-8.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .child(div().flex_none().w(px(58.)).text_caption(&style).child(time))
                .child(div().flex().flex_none().justify_center().w(px(16.)).child(sign))
                .children(plan.icon.as_ref().map(|icon| Picture::new(icon).size(px(18.))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_body(&style)
                        .when(is_over || is_done == Some(true), |this| this.text_color(c.text_tertiary))
                        .when(is_done == Some(true), |this| this.line_through())
                        .child(SharedString::from(plan.title.clone())),
                )
                .child(faces(plan))
        });
        div()
            .flex()
            .flex_col()
            .children(lines)
            .when(is_empty, |this| this.child(div().text_body(&style).text_color(c.text_tertiary).child("No events")))
            .into_any_element()
    }
}

/// How many hours there are from one to the next that is written.
fn step(scale: Scale) -> u8 {
    (apart() / scale.hour()).ceil().max(1.) as u8
}

/// Something to do on this day, at whatever time.
fn is_all_day_task(plan: &Plan, day: Date, zone: &TimeZone) -> bool {
    let (from, until) = span(day, &plan.occurrence, zone);
    matches!(plan.occurrence.look, Look::Task { .. }) && until - from >= 24.
}

fn name(whose: Whose, cx: &App) -> Div {
    let style = cx.style();
    let me: Uuid = cx.global::<Account>().me.person.id;
    let (face, words) = match whose {
        Some(person) => {
            let first = person.name.split_whitespace().next().unwrap_or(&person.name).to_owned();
            let words = if person.id == me { "You".into() } else { first };
            (Avatar::new(person.name.clone()).of(person.id).size(LEAST_FACE).into_any_element(), words)
        }
        None => (Icon::People.size(LEAST_FACE).into_any_element(), "Everyone at home".into()),
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().flex_none().child(face))
        .child(div().min_w_0().line_clamp(2).text_label(&style).child(words))
}

/// About how wide a few words of a caption are.
pub fn letters(text: &str) -> f32 {
    let letter = f32::from(pt(7.1));
    // Letters of the far east are as wide as they are high.
    let wide_letter = f32::from(pt(13.));
    text.chars().map(|character| if character < '\u{1100}' { letter } else { wide_letter }).sum()
}

/// About how wide the words are, with some room to spare. Asking the font for each of them in every frame would take
/// longer than the drawing.
fn words_of(plan: &Plan, time: Option<&str>) -> Words {
    let icon = if plan.icon.is_some() { 20. } else { 0. };
    let name = 18. + icon + letters(&plan.title);
    Words { name, with_time: name + time.map_or(0., |time| letters(time) + 5.) }
}

pub fn about(plan: &Plan) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    let it = &plan.occurrence;
    let mut lines = vec![plan.title.clone(), when(&it.when)];
    lines.extend(Some(plan.place.clone()).filter(|place| !place.is_empty()));
    let words = SharedString::from(lines.join("\n"));
    move |window, cx| Tooltip::new(words.clone()).build(window, cx)
}

/// Says where it is now on a line with colours. `down` is where its middle is.
fn knob(across: f32, down: Pixels, color: Hsla) -> Div {
    const SIZE: Pixels = px(11.);
    div()
        .absolute()
        .left(relative(across))
        .top(down - SIZE / 2.)
        .ml(-SIZE / 2.)
        .size(SIZE)
        .rounded_full()
        .bg(color)
        .border(px(2.))
        .border_color(white())
        .shadow(vec![BoxShadow {
            color: black().opacity(0.35),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        }])
}
