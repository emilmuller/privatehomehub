//! Three weeks as a chart: how warm and how cold each day gets, how sure that is, and how much rain or snow falls.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Div, FontWeight, Hsla, PathBuilder, Pixels, Point, Window, canvas, div, point, px,
    relative,
};
use hub_client::protocol::weather::LaterDay;
use hub_ui::{ActiveStyle, StyledText, high, region};
use jiff::civil::{Date, Weekday};

use crate::words;

/// A day has to be this wide for its numbers.
const LEAST: f32 = 40.;
/// Around the curves, for the degrees over and under them.
const AROUND: f32 = 26.;
const BARS: f32 = 64.;
/// So much in a day fills a bar.
const FULL: f64 = 20.;

/// `on_pick` hears of the day that somebody clicks.
pub fn draw(
    days: &[LaterDay],
    (today, last): (Date, Date),
    width: f32,
    on_pick: impl Fn(Date, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let inside = width - 40.;
    let each = inside / days.len().max(1) as f32;
    // In a narrow window, only some days have numbers.
    let every = (LEAST / each).ceil().max(1.) as usize;
    let has_words = |at: usize| at % every == 0;

    let scale = Scale::of(days);
    let on_pick = Rc::new(on_pick);
    // From the top, from 0 to 1.
    let down = |value: f64| 1. - scale.height(value);
    let warm = words::warmth(1., &style);
    let cold = words::warmth(-1., &style);
    let lines: Vec<[f32; 4]> =
        days.iter().map(|day| [down(day.range.1), down(day.high), down(day.low), down(day.range.0)]).collect();
    let freezing = scale.has(0.).then(|| {
        let line = div().absolute().left_0().right_0().h(px(1.)).top(relative(down(0.))).bg(c.control_border);
        // Beside the chart, where no other number is.
        let word = div().absolute().left(px(-16.)).top(px(-12.)).h(px(24.)).flex().items_center().text_caption(&style);
        line.child(word.child(region().temperature(0.)))
    });
    let curves = canvas(|_, _, _| (), move |bounds, (), window, _| paint(bounds, &lines, [warm, cold], window));
    let degrees = days.iter().enumerate().filter(|(at, _)| has_words(*at)).flat_map(|(at, day)| {
        let word = |value: f64, is_over: bool| {
            let word = div()
                .absolute()
                .left(px(each * at as f32 - LEAST / 2. + each / 2.))
                .w(px(LEAST))
                .top(relative(down(value)))
                .text_center()
                .letters(style.metrics.caption)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text);
            let word = if is_over { word.mt(px(-23.)) } else { word.mt(px(3.)).text_color(c.text_secondary) };
            word.child(region().temperature(value))
        };
        [word(day.high, true), word(day.low, false)]
    });

    let water = words::water(&style);
    let columns = days.iter().enumerate().map(|(at, day)| {
        let (date, on_pick, about) = (day.day, on_pick.clone(), about(day, today));
        let has_forecast = date <= last;
        let bar = (day.precipitation / FULL).clamp(0., 1.).sqrt() as f32 * (BARS - 18.);
        let amount = (day.precipitation >= 0.5 && has_words(at)).then(|| format!("{:.0}", day.precipitation));
        let is_sunday = date.weekday() == Weekday::Sunday;
        // The month is only said where it begins.
        let is_same_month = at.checked_sub(every).is_some_and(|before| days[before].day.month() == date.month());
        let number = date.strftime(if is_same_month { "%-d" } else { "%-d %b" }).to_string();
        let name = has_words(at).then(|| {
            let name = if date == today { "Today".into() } else { date.strftime("%a").to_string() };
            let name = div().text_strong(&style).when(is_sunday, |this| this.text_color(warm)).child(name);
            div()
                .flex()
                .flex_col()
                .items_center()
                .whitespace_nowrap()
                .child(name)
                .child(div().text_caption(&style).child(number))
        });
        div()
            .id(("later-day", at))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(gpui_kit::white().opacity(0.06)))
            .tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
            // Only the first days have hours to show.
            .when(has_forecast, |this| this.on_click(move |_, window, cx| on_pick(date, window, cx)))
            .child(div().flex_none().h(high(46.)).pt(px(6.)).children(name))
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .h(px(BARS))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_end()
                    .children(amount.map(|amount| div().text_fine(&style).text_color(c.text_secondary).child(amount)))
                    .when(day.precipitation >= 0.1, |this| {
                        this.child(
                            div().w(px((each - 14.).clamp(4., 24.))).h(px(bar.max(2.))).rounded_t(px(4.)).bg(water),
                        )
                    }),
            )
    });
    let mondays = days.iter().enumerate().filter(|(at, day)| *at > 0 && day.day.weekday() == Weekday::Monday);
    let mondays = mondays
        .map(|(at, _)| div().absolute().top_0().bottom_0().left(px(each * at as f32)).w(px(1.)).bg(c.control_border));

    let sign = |shape: Div, color: Hsla, name: &'static str| {
        let name = div().text_caption(&style).child(name);
        div().flex().items_center().gap(px(6.)).child(shape.bg(color)).child(name)
    };
    let line = || div().w(px(14.)).h(px(3.)).rounded_full();
    let shade = || div().w(px(14.)).h(px(10.)).rounded(px(3.));
    let legend = div()
        .flex()
        .flex_wrap()
        .flex_none()
        .gap_x(px(18.))
        .gap_y(px(4.))
        .pt(px(10.))
        .child(sign(line(), warm, "Highest temperature"))
        .child(sign(line(), cold, "Lowest temperature"))
        .child(sign(shade(), gpui_kit::white().opacity(SHADE), "80 % of outcomes"))
        .child(sign(shade(), water, "Precipitation in mm"))
        .child(div().flex_1())
        .child(div().text_caption(&style).child("21-day forecast from MET Norway"));

    let chart = div()
        .relative()
        .flex_1()
        .min_h_0()
        .children(mondays.collect::<Vec<_>>())
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(46. + AROUND))
                .bottom(px(BARS + AROUND))
                .children(freezing)
                .child(curves.absolute().inset_0())
                .children(degrees.collect::<Vec<_>>()),
        )
        .child(div().absolute().inset_0().flex().children(columns.collect::<Vec<_>>()));
    div().size_full().flex().flex_col().px(px(20.)).pt(px(8.)).pb(px(14.)).child(chart).child(legend).into_any_element()
}

const SHADE: f32 = 0.13;

fn about(day: &LaterDay, today: Date) -> String {
    let degrees = |celsius| region().temperature(celsius);
    let name = if day.day == today { "Today".into() } else { day.day.strftime("%A %-d %B").to_string() };
    let mut lines = vec![name, format!("{} to {}", degrees(day.low), degrees(day.high))];
    lines.push(format!("80 % chance of {} to {}", degrees(day.range.0), degrees(day.range.1)));
    let chance = day.chance.map(|chance| format!("{chance:.0} % chance of precipitation"));
    let amount = (day.precipitation >= 0.05).then(|| words::millimetres(day.precipitation));
    let falls: Vec<_> = amount.into_iter().chain(chance).collect();
    if !falls.is_empty() {
        lines.push(falls.join(", "));
    }
    lines.extend(
        day.frost.filter(|frost| (5. ..95.).contains(frost)).map(|frost| format!("{frost:.0} % chance of frost")),
    );
    lines.join("\n")
}

/// From the coldest that is likely to the warmest.
struct Scale {
    low: f64,
    span: f64,
}

impl Scale {
    fn of(days: &[LaterDay]) -> Self {
        let low = days.iter().map(|day| day.range.0).fold(f64::INFINITY, f64::min);
        let high = days.iter().map(|day| day.range.1).fold(f64::NEG_INFINITY, f64::max);
        let span = (high - low).max(8.);
        Self { low: (low + high - span) / 2., span }
    }

    fn height(&self, value: f64) -> f32 {
        ((value - self.low) / self.span) as f32
    }

    fn has(&self, value: f64) -> bool {
        (0. ..1.).contains(&self.height(value))
    }
}

/// The range as a shade, and the highest and the lowest temperatures as lines in it.
fn paint(bounds: Bounds<Pixels>, days: &[[f32; 4]], [warm, cold]: [Hsla; 2], window: &mut Window) {
    let each = bounds.size.width / days.len().max(1) as f32;
    let points = |which: usize| -> Vec<Point<Pixels>> {
        let at = |(index, day): (usize, &[f32; 4])| {
            point(bounds.left() + each * (index as f32 + 0.5), bounds.top() + bounds.size.height * day[which])
        };
        days.iter().enumerate().map(at).collect()
    };
    let along = |path: &mut PathBuilder, points: &[Point<Pixels>]| {
        for pair in points.windows(2) {
            let half = (pair[1].x - pair[0].x) / 2.;
            path.cubic_bezier_to(pair[1], point(pair[0].x + half, pair[0].y), point(pair[1].x - half, pair[1].y));
        }
    };
    let (over, mut under) = (points(0), points(3));
    under.reverse();
    if let (Some(first), Some(back)) = (over.first(), under.first()) {
        let mut area = PathBuilder::fill();
        area.move_to(*first);
        along(&mut area, &over);
        area.line_to(*back);
        along(&mut area, &under);
        area.close();
        if let Ok(area) = area.build() {
            window.paint_path(area, gpui_kit::white().opacity(SHADE));
        }
    }
    for (which, color) in [(1, warm), (2, cold)] {
        let points = points(which);
        let Some(first) = points.first() else { continue };
        let mut line = PathBuilder::stroke(px(2.5));
        line.move_to(*first);
        along(&mut line, &points);
        if let Ok(line) = line.build() {
            window.paint_path(line, color);
        }
    }
}
