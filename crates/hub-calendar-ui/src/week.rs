use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div, px, relative};
use hub_client::protocol::calendar::{EventStatus, Occurrence};
use hub_ui::{ActiveStyle, StyledText, glass, region};
use jiff::civil::{Date, Time};

use crate::{
    layout::{self, Block},
    month::{Dragged, event},
    page::{CalendarPage, Tints, View},
    sky::Daylight,
    words,
};

/// The height of an hour.
pub const HOUR: f32 = 54.;
const LABELS: f32 = 56.;
/// A day has to be this wide to show from when to when something is.
const ROOM_FOR_ENDS: f32 = 130.;
const LANE: f32 = 25.;

/// One day or a week, with its hours.
pub fn draw(page: &CalendarPage, _: &mut Window, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (from, to) = page.range();
    let count = (to - from).get_days() as usize;
    let visible = page.visible();
    let tints = page.tints(cx);

    let mut long: Vec<(usize, Date, Date)> = visible
        .iter()
        .enumerate()
        .filter(|(_, occurrence)| layout::is_bar(occurrence))
        .map(|(index, occurrence)| {
            let (first, last) = layout::days(occurrence, &page.zone);
            (index, first, last)
        })
        .collect();
    long.sort_by_key(|(_, first, last)| (*first, std::cmp::Reverse(*last)));
    let bars = layout::bars(long, from, count);
    let lanes = bars.iter().map(|bar| bar.lane + 1).max().unwrap_or(0).min(6);

    let days: Vec<Date> = (0..count).map(|day| words::days_after(from, day as i32)).collect();
    let mut strip = div().relative().flex().flex_none().ml(px(LABELS)).h(px(lanes as f32 * LANE + 10.));
    for day in &days {
        strip = strip.child(whole_day(*day, cx));
    }
    for bar in bars.iter().filter(|bar| bar.lane < lanes) {
        let occurrence = &visible[bar.index];
        let tint = tints.of(occurrence, cx);
        let radius = px(if style.metrics.control_radius > px(6.) { 6. } else { 4. });
        strip = strip.child(
            div()
                .absolute()
                .top(px(4. + bar.lane as f32 * LANE))
                .h(px(LANE - 3.))
                .left(relative(bar.from as f32 / count as f32))
                .w(relative((bar.to - bar.from + 1) as f32 / count as f32))
                .pl(px(if bar.continues_before { 0. } else { 3. }))
                .pr(px(if bar.continues_after { 0. } else { 3. }))
                .child(
                    event(("whole", bar.index), page, occurrence, tint, cx)
                        .flex()
                        .items_center()
                        .size_full()
                        .px(px(8.))
                        .when(!bar.continues_before, |this| this.rounded_l(radius))
                        .when(!bar.continues_after, |this| this.rounded_r(radius))
                        .bg(tint.solid)
                        .hover(|this| this.opacity(0.88))
                        .text_caption(&style)
                        .text_color(tint.on_solid)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(div().overflow_hidden().whitespace_nowrap().child(occurrence.title.clone())),
                ),
        );
    }

    let light = page.sky.on(if from <= page.today && page.today < to { page.today } else { from }, &page.zone, cx);
    let mut grid = div().relative().flex().flex_none().w_full().h(px(24. * HOUR)).child(hour_labels(page, &light, cx));
    for day in &days {
        grid = grid.child(column(page, *day, &visible, &tints, cx));
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .relative()
        .rounded(style.metrics.card_radius)
        .child(glass(style.metrics.card_radius))
        // Keeps the square ends of what scrolls away from the round corners of the glass.
        .px(px(8.))
        .pb(px(8.))
        .child(
            div()
                .flex()
                .flex_none()
                .pl(px(LABELS))
                .children(days.iter().map(|day| heading(page, *day, cx)).collect::<Vec<_>>()),
        )
        .child(strip.border_b_1().border_color(c.divider))
        .child(div().id("hours").flex_1().min_h_0().overflow_y_scroll().track_scroll(&page.hours).child(grid))
        .into_any_element()
}

fn heading(page: &CalendarPage, day: Date, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let is_today = day == page.today;
    let alone = page.view == View::Day;
    let light = page.sky.on(day, &page.zone, cx);
    let (lit, unlit) = crate::tint::moon(&style);
    let name = div()
        .text_caption(&style)
        .when(is_today, |this| this.text_color(c.accent_text).font_weight(gpui_kit::FontWeight::SEMIBOLD))
        .child(day.strftime(if alone { "%A" } else { "%a" }).to_string());
    let number = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded_full()
        .text_subtitle(&style)
        .text_size(px(18.))
        .when(is_today, |this| this.bg(c.accent).text_color(c.on_accent))
        .child(day.day().to_string());
    let moon = light.moon.draw(px(13.), lit, unlit);
    let heading = div()
        .id(SharedString::from(format!("heading-{day}")))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(9.))
        .pt(px(9.))
        .pb(px(5.));
    if alone {
        let mut facts = Vec::new();
        if let (Some(rise), Some(set)) = (light.rise, light.set) {
            facts.push(format!("Sunrise {}, sunset {}", region().time(rise), region().time(set)));
        }
        facts.push(light.moon.name().to_owned());
        return heading
            .px(px(10.))
            .child(number)
            .child(name)
            .child(div().flex_1())
            .child(div().text_caption(&style).child(facts.join("  \u{b7}  ")))
            .child(moon)
            .into_any_element();
    }
    heading
        .flex_col()
        .gap(px(2.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.open_day(day, cx)))
        .child(div().flex().items_center().gap(px(5.)).child(name).child(moon))
        .child(number)
        .into_any_element()
}

/// Where whole days are, above the hours.
fn whole_day(day: Date, cx: &mut Context<CalendarPage>) -> AnyElement {
    let c = cx.style().colors.clone();
    div()
        .id(SharedString::from(format!("whole-{day}")))
        .flex_1()
        .h_full()
        .border_l_1()
        .border_color(c.divider)
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(cx.listener(move |this, _, window, cx| this.new_event(day.at(9, 0, 0, 0), true, window, cx)))
        .into_any_element()
}

/// The hours, on the sky of that day.
fn hour_labels(page: &CalendarPage, light: &Daylight, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let now = f32::from(page.now.hour()) + f32::from(page.now.minute()) / 60.;
    let shows_today = page.range().0 <= page.today && page.today < page.range().1;
    div()
        .relative()
        .flex_none()
        .w(px(LABELS))
        .h_full()
        .child(light.painted())
        .children(
            (1..24)
                .map(|hour| {
                    // Out of the way of the current time.
                    let hidden = shows_today && (now - hour as f32).abs() < 0.28;
                    div()
                        .absolute()
                        .top(px(hour as f32 * HOUR - 8.))
                        .right(px(9.))
                        .text_caption(&style)
                        .text_size(px(11.))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(if light.darkness(hour as usize) > 0.25 {
                            gpui_kit::white().opacity(0.86)
                        } else {
                            gpui_kit::black().opacity(0.62)
                        })
                        .when(hidden, |this| this.invisible())
                        .child(region().time(Time::constant(hour, 0, 0, 0)))
                })
                .collect::<Vec<_>>(),
        )
        .when(shows_today, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(now * HOUR - 9.))
                    .right(px(4.))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(style.colors.critical)
                    .text_caption(&style)
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(if style.dark { gpui_kit::black() } else { gpui_kit::white() })
                    .child(region().time(page.now.time())),
            )
        })
        .into_any_element()
}

fn column(
    page: &CalendarPage,
    day: Date,
    visible: &[Occurrence],
    tints: &Tints,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let highlight = c.accent.opacity(0.14);
    let weekend = matches!(day.weekday(), jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday);
    let night = gpui_kit::rgb(if style.dark { 0x05070f } else { 0x2b3a86 });
    let night = gpui_kit::Hsla::from(night).opacity(if style.dark { 0.34 } else { 0.07 });
    let slots = (0..48).map(|half: i8| {
        let time = day.at(half / 2, half % 2 * 30, 0, 0);
        div()
            .id(("slot", half as usize))
            .h(px(HOUR / 2.))
            .w_full()
            .when(half % 2 == 0 && half > 0, |this| this.border_t_1().border_color(c.divider))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, window, cx| this.new_event(time, false, window, cx)))
            .drag_over::<Dragged>(move |this, _, _, _| this.bg(highlight))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                this.move_to(&dragged.0, time, window, cx);
            }))
            .into_any_element()
    });
    let slots: Vec<AnyElement> = slots.collect();
    let blocks = layout::blocks(visible.iter().enumerate(), day, &page.zone);
    let blocks: Vec<AnyElement> =
        blocks.into_iter().map(|block| draw_block(page, &visible[block.index], block, tints, cx)).collect();
    let now = (f32::from(page.now.hour()) + f32::from(page.now.minute()) / 60.) * HOUR;

    div()
        .id(SharedString::from(format!("column-{day}")))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .border_l_1()
        .border_color(c.divider)
        .when(weekend, |this| this.bg(c.subtle_pressed.opacity(0.6)))
        .child(page.sky.on(day, &page.zone, cx).shade(night))
        .children(slots)
        .child(div().absolute().top_0().bottom_0().left(px(2.)).right(px(8.)).children(blocks))
        .when(day == page.today, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(now - 1.))
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(c.critical)
                    .child(div().absolute().top(px(-4.)).left(px(-5.)).size(px(10.)).rounded_full().bg(c.critical)),
            )
        })
        .into_any_element()
}

fn draw_block(
    page: &CalendarPage,
    occurrence: &Occurrence,
    block: Block,
    tints: &Tints,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let over = page.zone.to_datetime(occurrence.ends_at) <= page.now;
    let tint = tints.of(occurrence, cx);
    let tint = if over { tint.faded(&style) } else { tint };
    let height = block.height * 24. * HOUR;
    let days = if page.view == View::Day { 1. } else { 7. };
    let width = page.room.get().0 / days * block.width;
    let wide = width > ROOM_FOR_ENDS;
    // Words are never broken into pieces. In a narrow block the end of the line is cut off instead.
    let longest = occurrence.title.split_whitespace().map(|word| word.chars().count()).max().unwrap_or(0);
    let one_line = height <= 62. || longest as f32 * 7.6 > width - 30.;
    let time = |moment| region().time(page.zone.to_datetime(moment).time());
    let tentative = occurrence.status == EventStatus::Tentative;
    let radius = px(if style.metrics.control_radius > px(6.) { 8. } else { 5. });
    let time = div().flex_none().truncate().text_size(px(11.)).line_height(px(15.)).opacity(0.8).child(
        if height > 40. && wide {
            format!("{} to {}", time(occurrence.starts_at), time(occurrence.ends_at))
        } else {
            time(occurrence.starts_at)
        },
    );
    let title = div()
        .min_w_0()
        .text_size(px(12.5))
        .line_height(px(16.))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(occurrence.title.clone());
    let drawn = event(("block", block.index), page, occurrence, tint, cx)
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(radius)
        .bg(tint.soft)
        .hover(|this| this.bg(tint.soft_hover))
        .when(tentative, |this| this.border_1().border_dashed().border_color(tint.solid))
        .text_color(tint.text)
        .child(div().absolute().left_0().top_0().bottom_0().w(px(4.)).bg(tint.solid))
        .child(
            div()
                .flex()
                .size_full()
                .pl(px(11.))
                .pr(px(6.))
                .when(height > 40., |this| this.flex_col().pt(px(5.)))
                .when(height <= 40., |this| this.items_center().gap(px(6.)))
                .child(title.when(one_line, |this| this.overflow_hidden().whitespace_nowrap()))
                .when(width > 44., |this| this.child(time))
                .when(height > 78. && !occurrence.location.is_empty(), |this| {
                    this.child(div().truncate().text_size(px(11.)).opacity(0.8).child(occurrence.location.clone()))
                }),
        );
    div()
        .absolute()
        .top(relative(block.top))
        .h(relative(block.height))
        .left(relative(block.left))
        .w(relative(block.width))
        .p(px(1.))
        .child(drawn)
        .into_any_element()
}
