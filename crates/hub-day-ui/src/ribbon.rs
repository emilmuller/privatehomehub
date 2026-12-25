//! The day as a line: how light it is, what is on, and where it is now. Home has one for whoever looks, and one for each
//! of the family.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, BoxShadow, ClickEvent, Div, Hsla, Pixels, Size, Window, div, point, px, relative};
use hub_app::Account;
use hub_calendar_ui::{
    LINE, Plan, Tint,
    board::{about, span},
    day, open_event, show_family,
};
use hub_client::protocol::{Person, calendar::Look};
use hub_ui::{ActiveStyle, Avatar, HomeTile, Icon, StyledText, TILE_NAME, region, tile_name};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::Today;

/// How high the line is, and what is on it.
const LIGHT: Pixels = px(2.);
const ON: Pixels = px(7.);
/// Easier to hit than it looks.
const REACH: Pixels = px(16.);
/// The hours below it.
const HOURS: Pixels = px(15.);
/// Somebody in the schedule has at least this much, and at most that.
const ROW: Pixels = px(17.);
const ROOMY: Pixels = px(28.);

/// The hours that are shown.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hours {
    first: f32,
    last: f32,
}

impl Hours {
    /// When people are awake, and more if something is on at night.
    fn around(spans: impl Iterator<Item = (f32, f32)>) -> Self {
        spans.fold(Self { first: 7., last: 23. }, |Self { first, last }, (from, until)| Self {
            first: first.min(from.floor()),
            last: last.max(until.ceil()).min(24.),
        })
    }

    /// How far across an hour is, from 0 to 1.
    fn across(&self, hour: f32) -> f32 {
        ((hour - self.first) / (self.last - self.first)).clamp(0., 1.)
    }

    /// Those that are written below the line. One at its end would stick out.
    fn written(&self) -> impl Iterator<Item = (i8, f32)> + use<> {
        let all = *self;
        (0..24_i8)
            .step_by(4)
            .map(move |hour| (hour, all.across(f32::from(hour))))
            .filter(|(_, at)| (0.03..0.97).contains(at))
    }
}

/// Everything that is on, and when. What lasts all day says nothing about when.
fn plans(today: &Today, cx: &App) -> Vec<(Plan, (f32, f32))> {
    let (now, day) = (ZonedDateTime::now(), today.date());
    // Anybody in the room sees it.
    let plans = today.everybody().read(cx).on(day, cx).unwrap_or_default().into_iter().map(Plan::covered);
    let plans = plans.filter(|plan| !plan.is_mark && plan.occurrence.look == Look::Event);
    let plans = plans.map(|plan| {
        let when = span(day, &plan, now.time_zone());
        (plan, when)
    });
    plans.filter(|(_, (from, until))| until - from < 24.).collect()
}

/// The day of whoever looks, with the hours below it. It is [`LINE`] high.
pub fn my_day(today: &Today, cx: &App) -> AnyElement {
    let me = cx.global::<Account>().me.person.id;
    let plans = plans(today, cx);
    let hours = Hours::around(plans.iter().map(|(_, when)| *when));
    let now = now(today, hours).map(|at| mark(at, cx));
    let line = line(today, &plans, me, hours, cx).children(now);
    div().h(LINE).child(line).child(below(hours, cx)).into_any_element()
}

/// Everybody's day, each on a line of their own. None as long as nobody is known.
pub fn schedule(today: &Today, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    let people = today.people(cx);
    if people.is_empty() {
        return None;
    }
    let date = today.date();
    let inside = HomeTile::inside(room);
    let is_tall = HomeTile::is_tall(room);
    let height = inside.height - HOURS - if is_tall { TILE_NAME + px(8.) } else { px(0.) };
    let most = (height / ROW).floor().max(1.) as usize;
    let row = (height / people.len().min(most) as f32).floor().clamp(ROW, ROOMY);
    let plans = plans(today, cx);
    let hours = Hours::around(plans.iter().map(|(_, when)| *when));
    let face = row - px(3.);
    let face = face.min(px(22.));
    let gap = px(10.);
    let rows = people.iter().take(most).map(|person: &Person| {
        let line = div().flex_1().min_w_0().child(line(today, &plans, person.id, hours, cx));
        let face = Avatar::new(person.name.clone()).of(person.id).size(face);
        div().flex().flex_none().items_center().gap(gap).h(row).child(face).child(line)
    });
    let rows = div().flex().flex_col().children(rows.collect::<Vec<_>>());
    // It is the same moment for everybody.
    let now = now(today, hours).map(|at| {
        let lines = div().absolute().top_0().bottom(HOURS).left(face + gap).right_0();
        lines.child(mark(at, cx))
    });
    let rows = rows.child(below(hours, cx).ml(face + gap));
    let rows = div().relative().flex_none().child(rows).children(now);
    let go = move |_: &ClickEvent, _: &mut Window, cx: &mut App| show_family(date, cx);
    let tile = HomeTile::new("family-schedule", "Family schedule", go);
    if !is_tall {
        return Some(tile.child(div().size_full().flex().flex_col().justify_center().child(rows)).into_any_element());
    }
    // In the evening it is about the next day already.
    let now = ZonedDateTime::now().date();
    let other = (date != now).then(|| {
        let name = div().flex_none().text_caption(&cx.style()).child(day(date, now));
        name.into_any_element()
    });
    Some(tile.child(tile_name(Icon::People, "Family schedule", other, cx)).child(rows).into_any_element())
}

/// The day of one person. A click on something that is on opens that.
fn line(today: &Today, plans: &[(Plan, (f32, f32))], whose: Uuid, hours: Hours, cx: &App) -> Div {
    let style = cx.style();
    let light = style.colors.text;
    let (now, day) = (ZonedDateTime::now(), today.date());
    let its = plans.iter().filter(|(plan, _)| plan.whose.is_empty() || plan.whose.contains(&whose));
    let on = its.enumerate().map(|(index, (plan, (from, until)))| {
        let is_over = plan.occurrence.ends_at <= now.timestamp();
        let color = if is_over { light.opacity(0.42) } else { Tint::of(&plan.color, &style).solid };
        let it = plan.occurrence.clone();
        let (from, until) = (hours.across(*from), hours.across(*until));
        div()
            .id((gpui_kit::ElementId::from(gpui_kit::SharedString::from(whose.to_string())), index.to_string()))
            .group("on")
            .role(gpui_kit::Role::Button)
            .aria_label(plan.title.clone())
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(from))
            .w(relative(until - from))
            .min_w(px(8.))
            .flex()
            .items_center()
            .tooltip(about(plan, day))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                open_event(it.clone(), window, cx);
            })
            // A hair apart from what comes right after it.
            .child(
                div().w_full().h(ON).pr(px(1.)).child(
                    div()
                        .size_full()
                        .rounded_full()
                        .bg(color)
                        .group_hover("on", |this| this.shadow(vec![shine(color.opacity(0.7), 9.)])),
                ),
            )
    });
    let on: Vec<AnyElement> = on.map(IntoElement::into_any_element).collect();
    let shown = hours.first as usize..hours.last as usize;
    let gleam =
        div().absolute().inset_0().rounded_full().overflow_hidden().child(today.light(day, cx).gleam(shown, light));
    div()
        .relative()
        .h(REACH)
        .child(div().absolute().left_0().right_0().top((REACH - LIGHT) / 2.).h(LIGHT).opacity(0.6).child(gleam))
        .children(on)
}

/// Where it is now on the line, if it is on it.
fn now(today: &Today, hours: Hours) -> Option<f32> {
    let now = ZonedDateTime::now();
    let at = f32::from(now.hour()) + f32::from(now.minute()) / 60.;
    let is_there = today.date() == now.date() && (hours.first..=hours.last).contains(&at);
    is_there.then(|| hours.across(at))
}

/// The hours, below where they are on the line.
fn below(hours: Hours, cx: &App) -> Div {
    const WIDE: Pixels = px(48.);
    let style = cx.style();
    let names = hours.written().map(|(hour, at)| {
        div()
            .absolute()
            .left(relative(at))
            .ml(-WIDE / 2.)
            .w(WIDE)
            .text_center()
            .text_caption(&style)
            .line_height(HOURS)
            .child(region().hour(hour))
    });
    div().relative().flex_none().h(HOURS).children(names.collect::<Vec<_>>())
}

fn shine(color: Hsla, reach: f32) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(reach), spread_radius: px(0.), inset: false }
}

/// Where it is now, as in the calendar.
fn mark(across: f32, cx: &App) -> Div {
    const DOT: Pixels = px(8.);
    let color = cx.style().colors.critical;
    let dot = div().absolute().top_0().left_0().size(DOT).rounded_full().bg(color);
    let line = div().absolute().top_0().bottom_0().left((DOT - px(2.)) / 2.).w(px(2.)).rounded_full().bg(color);
    div().absolute().left(relative(across)).top(-DOT / 2.).bottom_0().ml(-DOT / 2.).w(DOT).child(line).child(dot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_has_all_that_is_on() {
        let day = Hours::around([(9., 10.), (18., 20.)].into_iter());
        assert_eq!(day, Hours { first: 7., last: 23. });
        assert_eq!(day.across(15.), 0.5);
        assert_eq!(day.written().map(|(hour, _)| hour).collect::<Vec<_>>(), [8, 12, 16, 20]);
        let long = Hours::around([(5.5, 6.), (22., 24.)].into_iter());
        assert_eq!(long, Hours { first: 5., last: 24. });
    }
}
