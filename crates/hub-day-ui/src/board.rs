//! Everybody's day, hour by hour: a row for each of them, under the light and the weather of the day.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Entity, FontWeight, Pixels, SharedString, Stateful, Window, div, px};
use hub_app::Account;
use hub_calendar_ui::{Everybody, Plan, Tint, done, open_event, when};
use hub_client::protocol::{Person, calendar::Look, weather::Forecast};
use hub_ui::{ActiveStyle, Avatar, Icon, Picture, StyledText, daylight::Daylight, region};
use hub_weather_ui::icon as weather_icon;
use jiff::{ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    hours::{Place, Scale, Side, arrange, hour_on, span},
    ribbon::knob,
};

/// One line of things that are on, and what is drawn of it.
const LANE: f32 = 32.;
const BAR: f32 = 27.;
/// Narrower than this, a day is a list: hours side by side would be too narrow to say anything.
pub const LEAST: f32 = 620.;
/// The hours are written so far apart, or further.
const APART: f32 = 74.;
/// The light, and where it is below the top.
const LIGHT: f32 = 5.;

pub struct Board<'a> {
    pub everybody: &'a Entity<Everybody>,
    pub day: Date,
    pub now: &'a ZonedDateTime,
    pub people: &'a [Person],
    pub plans: &'a [Plan],
    pub forecast: Option<&'a Forecast>,
    pub light: Rc<Daylight>,
    pub width: f32,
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
        let everybody = Some((None, of(None))).filter(|(_, plans)| !plans.is_empty());
        everybody.into_iter().chain(self.people.iter().map(|person| (Some(person), of(Some(person))))).collect()
    }

    // Hour by hour

    fn hours(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let names = if self.width < 860. { 104. } else { 136. };
        let zone = self.zone();
        let is_today = self.day == self.now.date();
        let now = hour_on(self.day, self.now.timestamp(), zone);
        let lasts = |(from, until): &(f32, f32)| until - from < 24.;
        let spans = self.plans().filter(|(_, plan)| plan.occurrence.look == Look::Event);
        let spans = spans.map(|(_, plan)| span(self.day, plan, zone)).filter(lasts);
        let scale = Scale::around(spans.chain(is_today.then_some((now, now))), self.width - names);

        let rows = self.rows();
        let rows = rows.iter().enumerate().map(|(index, (whose, plans))| {
            div()
                .flex()
                .items_center()
                .min_h(px(LANE + 12.))
                .py(px(6.))
                .when(index > 0, |this| this.border_t_1().border_color(c.divider))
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
            div().absolute().left(px(x - 0.5)).top(px(down)).bottom_0().w(px(1.)).bg(c.accent.opacity(0.8))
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
                    .when(is_today, |this| this.child(knob(now, px(LIGHT / 2.), c.accent))),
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
            .map(|(_, plan)| (span(self.day, plan, self.zone()), words_width(plan, self.time(plan).as_deref())))
            .collect();
        let (places, lanes) = arrange(&things, scale);
        let drawn = bars.iter().zip(places).map(|((index, plan), place)| self.bar(*index, plan, place, cx));
        let is_empty = plans.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(scale.width))
            .when(is_empty, |this| {
                this.child(div().text_body(&style).text_color(style.colors.text_tertiary).child("Nothing planned"))
            })
            .when(lanes > 0, |this| {
                this.child(div().relative().h(px(LANE * lanes as f32 - (LANE - BAR))).children(drawn))
            })
            .when(!tasks.is_empty(), |this| {
                let tasks = tasks.iter().map(|(index, plan)| self.task(*index, plan, cx));
                let room = if lanes > 0 { px(5.) } else { px(0.) };
                this.child(div().flex().flex_wrap().gap(px(6.)).pt(room).children(tasks))
            })
    }

    /// When it begins, if it begins on this day.
    fn time(&self, plan: &Plan) -> Option<String> {
        let (from, until) = span(self.day, plan, self.zone());
        (from > 0. || until < 24.).then(|| region().time(self.zone().to_datetime(plan.occurrence.starts_at).time()))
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
                .text_size(px(12.5))
                .line_height(px(BAR))
                .text_color(color)
                .children(plan.icon.as_ref().map(|icon| Picture::new(icon).size(px(15.))))
                .children(self.time(plan).map(|time| div().flex_none().opacity(0.72).child(time)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(SharedString::from(plan.occurrence.title.clone())),
                )
        };
        let is_within = place.words == Side::Within;
        let bar = div()
            .flex_none()
            .w(px(place.width))
            .h_full()
            .rounded(px(7.))
            .overflow_hidden()
            .border_1()
            .border_color(tint.solid.opacity(0.35))
            .bg(if is_within { tint.soft } else { tint.solid })
            .group_hover("plan", move |this| this.bg(if is_within { tint.soft_hover } else { tint.solid }))
            .when(is_within, |this| this.px(px(7.)).child(words(tint.text)));
        let beside = |after: bool| {
            let color = if is_over { c.text_tertiary } else { c.text };
            div().flex().flex_none().w(px(place.room)).when(!after, |this| this.justify_end()).child(words(color))
        };
        let left = if place.words == Side::Before { place.left - place.room - 4. } else { place.left };
        let shown = plan.occurrence.clone();
        div()
            .id(("plan", index))
            .group("plan")
            .absolute()
            .left(px(left))
            .top(px(LANE * place.lane as f32))
            .h(px(BAR))
            .flex()
            .gap(px(4.))
            .cursor_pointer()
            .on_click(move |_, window, cx| open_event(shown.clone(), window, cx))
            .tooltip(about(plan, self.now.date()))
            .when(place.words == Side::Before, |this| this.child(beside(false)))
            .child(bar)
            .when(place.words == Side::After, |this| this.child(beside(true)))
    }

    /// Something to do, with a circle that ticks it off.
    fn task(&self, index: usize, plan: &Plan, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        let is_done = done(&plan.occurrence) == Some(true);
        let tint = Tint::of(&plan.color, &style);
        let everybody = self.everybody.clone();
        let (ticked, shown) = (plan.occurrence.clone(), plan.occurrence.clone());
        let circle = div()
            .id(("tick", index))
            .role(gpui_kit::Role::CheckBox)
            .aria_label(if is_done { "Not done after all" } else { "Done" })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(14.))
            .rounded_full()
            .border(px(1.5))
            .border_color(tint.solid)
            .hover(|this| this.bg(tint.solid.opacity(0.3)))
            .when(is_done, |this| this.bg(tint.solid).text_color(tint.on_solid).child(Icon::Check.size(px(10.))))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                everybody.update(cx, |everybody, cx| everybody.tick(&ticked, cx));
            });
        div()
            .id(("task", index))
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(BAR - 3.))
            .pl(px(6.))
            .pr(px(9.))
            .rounded_full()
            .border_1()
            .border_color(c.divider)
            .text_size(px(12.5))
            .text_color(if is_done { c.text_tertiary } else { c.text })
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(move |_, window, cx| open_event(shown.clone(), window, cx))
            .child(circle)
            .child(
                div()
                    .when(is_done, |this| this.line_through())
                    .child(SharedString::from(plan.occurrence.title.clone())),
            )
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
                people.take(4).map(|person| Avatar::new(person.name.clone()).of(person.id).size(px(22.))).collect();
            div().flex().flex_none().gap(px(3.)).children(faces)
        };
        let lines = plans.into_iter().map(|(index, plan)| {
            let is_over = plan.occurrence.ends_at <= self.now.timestamp();
            let tint = Tint::of(&plan.color, &style);
            let time = match done(&plan.occurrence) {
                Some(_) if self.time(plan).is_none() => "To do".into(),
                _ => self.time(plan).unwrap_or_else(|| "All day".into()),
            };
            let shown = plan.occurrence.clone();
            div()
                .id(("line", index))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(7.))
                .mx(px(-8.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .cursor_pointer()
                .on_click(move |_, window, cx| open_event(shown.clone(), window, cx))
                .child(div().flex_none().w(px(58.)).text_caption(&style).child(time))
                .child(div().flex_none().w(px(4.)).h(px(20.)).rounded_full().bg(tint.solid))
                .children(plan.icon.as_ref().map(|icon| Picture::new(icon).size(px(18.))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_body(&style)
                        .when(is_over, |this| this.text_color(c.text_tertiary))
                        .child(SharedString::from(plan.occurrence.title.clone())),
                )
                .child(faces(plan))
        });
        div()
            .flex()
            .flex_col()
            .children(lines)
            .when(is_empty, |this| {
                this.child(div().text_body(&style).text_color(c.text_tertiary).child("Nobody has anything planned"))
            })
            .into_any_element()
    }
}

/// How many hours there are from one to the next that is written.
fn step(scale: Scale) -> u8 {
    (APART / scale.hour()).ceil().max(1.) as u8
}

/// Something to do on this day, at whatever time.
fn is_all_day_task(plan: &Plan, day: Date, zone: &TimeZone) -> bool {
    let (from, until) = span(day, plan, zone);
    matches!(plan.occurrence.look, Look::Task { .. }) && until - from >= 24.
}

fn name(whose: Whose, cx: &App) -> Div {
    let style = cx.style();
    const FACE: Pixels = px(28.);
    let me: Uuid = cx.global::<Account>().me.person.id;
    let (face, words) = match whose {
        Some(person) => {
            let first = person.name.split_whitespace().next().unwrap_or(&person.name).to_owned();
            let words = if person.id == me { "You".into() } else { first };
            (Avatar::new(person.name.clone()).of(person.id).size(FACE).into_any_element(), words)
        }
        None => (Icon::People.size(FACE).into_any_element(), "Everybody".into()),
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().flex_none().child(face))
        .child(div().min_w_0().truncate().text_label(&style).child(words))
}

/// About how wide the words are, with some room to spare. Asking the font for each of them in every frame would take
/// longer than the drawing.
fn words_width(plan: &Plan, time: Option<&str>) -> f32 {
    const LETTER: f32 = 7.1;
    // Letters of the far east are as wide as they are high.
    let letters = |text: &str| text.chars().map(|letter| if letter < '\u{1100}' { LETTER } else { 13. }).sum::<f32>();
    let icon = if plan.icon.is_some() { 20. } else { 0. };
    18. + icon + letters(&plan.occurrence.title) + time.map_or(0., |time| letters(time) + 5.)
}

fn about(plan: &Plan, today: Date) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    let it = &plan.occurrence;
    let mut lines = vec![it.title.clone(), when(&it.when, today)];
    lines.extend(Some(it.location.clone()).filter(|place| !place.is_empty()));
    let words = SharedString::from(lines.join("\n"));
    move |window, cx| Tooltip::new(words.clone()).build(window, cx)
}

/// The faces of the family, for the way to this.
pub fn faces(people: &[Person]) -> Vec<AnyElement> {
    let face = |person: &Person| {
        div().ml(px(-6.)).child(Avatar::new(person.name.clone()).of(person.id).size(px(22.))).into_any_element()
    };
    people.iter().take(5).map(face).collect()
}
