use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div, px, relative};
use hub_client::protocol::calendar::{EventStatus, Occurrence};
use hub_ui::{ActiveStyle, StyledText, region};
use jiff::civil::{Date, Time};

use crate::{
    layout::{self, Block},
    month::{Dragged, event},
    page::{CalendarPage, Tints},
    words,
};

/// The height of an hour.
pub const HOUR: f32 = 54.;
const LABELS: f32 = 58.;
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
                        .child(div().truncate().child(occurrence.title.clone())),
                ),
        );
    }

    let mut grid = div().relative().flex().flex_none().w_full().h(px(24. * HOUR)).child(hour_labels(page, cx));
    for day in &days {
        grid = grid.child(column(page, *day, &visible, &tints, cx));
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(style.metrics.card_radius)
        .border_1()
        .border_color(c.card_border)
        .bg(c.card)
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
    div()
        .id(SharedString::from(format!("heading-{day}")))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .pt(px(10.))
        .pb(px(6.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.open_day(day, cx)))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(32.))
                .rounded_full()
                .text_subtitle(&style)
                .text_size(px(18.))
                .when(is_today, |this| this.bg(c.accent).text_color(c.on_accent))
                .child(day.day().to_string()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_caption(&style)
                .when(is_today, |this| this.text_color(c.accent_text).font_weight(gpui_kit::FontWeight::SEMIBOLD))
                .child(day.strftime("%A").to_string()),
        )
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

fn hour_labels(page: &CalendarPage, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let now = f32::from(page.now.hour()) + f32::from(page.now.minute()) / 60.;
    let shows_today = page.range().0 <= page.today && page.today < page.range().1;
    div()
        .relative()
        .flex_none()
        .w(px(LABELS))
        .h_full()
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
                        .text_color(style.colors.text_tertiary)
                        .when(hidden, |this| this.invisible())
                        .child(region().time(Time::constant(hour, 0, 0, 0)))
                })
                .collect::<Vec<_>>(),
        )
        .when(shows_today, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(now * HOUR - 8.))
                    .right(px(7.))
                    .text_caption(&style)
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(style.colors.critical)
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
        .when(weekend, |this| this.bg(c.subtle_pressed))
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
    let tint = tints.of(occurrence, cx);
    let height = block.height * 24. * HOUR;
    let over = page.zone.to_datetime(occurrence.ends_at) <= page.now;
    let time = |moment| region().time(page.zone.to_datetime(moment).time());
    let tentative = occurrence.status == EventStatus::Tentative;
    let radius = px(if style.metrics.control_radius > px(6.) { 8. } else { 5. });
    let time =
        div().flex_none().truncate().text_size(px(11.)).line_height(px(15.)).opacity(0.8).child(if height > 40. {
            format!("{} to {}", time(occurrence.starts_at), time(occurrence.ends_at))
        } else {
            time(occurrence.starts_at)
        });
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
        .when(over, |this| this.opacity(0.62))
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
                .child(title.when(height <= 62., |this| this.truncate()))
                .child(time)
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
