use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Render, SharedString, Window, div, px, relative};
use hub_client::protocol::calendar::{EventStatus, Occurrence};
use hub_ui::{ActiveStyle, StyledText, glass, region};
use jiff::civil::Date;

use crate::{
    layout::{self, Bar},
    page::{CalendarPage, Tints},
    tint::Tint,
    words,
};

/// An event on its way to another day.
pub struct Dragged(pub Occurrence);

/// What is under the pointer while it is.
pub struct Ghost {
    pub title: SharedString,
    pub tint: Tint,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        div()
            .max_w(px(220.))
            .px(px(10.))
            .py(px(5.))
            .rounded(style.metrics.control_radius)
            .bg(self.tint.solid)
            .shadow_lg()
            .text_caption(&style)
            .text_color(self.tint.on_solid)
            .truncate()
            .child(self.title.clone())
    }
}

/// How far down the first event of a day is, and how far apart they are.
const TOP: f32 = 31.;
const LANE: f32 = 22.;
const WEEK_NUMBERS: f32 = 26.;
const NAMES: f32 = 26.;
/// A day has to be this wide to show times next to the names.
const ROOM_FOR_TIMES: f32 = 128.;
const ROOM_FOR_NAMES: f32 = 104.;
/// In a day that has no room for names at all.
const MOST_DOTS: usize = 6;

pub fn draw(page: &CalendarPage, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let first = region().first_weekday;
    let weeks = layout::month_weeks(page.day, first);
    let height = (page.room.get().1 - NAMES - 2.) / weeks.len() as f32;
    let lanes = ((height - TOP - 1.) / LANE).floor().max(1.) as usize;

    let mut items: Vec<Item> = page.visible().into_iter().map(|occurrence| Item::new(occurrence, page)).collect();
    // Bars first and the longest of them on top, then everything with a time.
    items.sort_by_key(|item| (!item.bar, item.first, std::cmp::Reverse(item.last), item.occurrence.starts_at));
    let items = Rc::new(items);
    let tints = page.tints(cx);

    // The longest name, Wednesday, or the same three letters for all of them.
    let names = if page.room.get().0 / 7. > ROOM_FOR_NAMES { "%A" } else { "%a" };
    let names = (0..7).map(|day| {
        let day = words::days_after(weeks[0], day);
        div().flex_1().min_w_0().px(px(10.)).truncate().child(day.strftime(names).to_string())
    });
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_none()
                .h(px(NAMES))
                .pl(px(WEEK_NUMBERS))
                .text_caption(&style)
                .children(names.collect::<Vec<_>>()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .relative()
                .rounded(style.metrics.card_radius)
                .child(glass(style.metrics.card_radius))
                .children(
                    weeks
                        .iter()
                        .enumerate()
                        .map(|(index, start)| {
                            week(page, *start, (index == 0, index + 1 == weeks.len()), &items, lanes, &tints, cx)
                        })
                        .collect::<Vec<_>>(),
                ),
        )
        .into_any_element()
}

struct Item {
    occurrence: Occurrence,
    first: Date,
    last: Date,
    bar: bool,
}

impl Item {
    fn new(occurrence: Occurrence, page: &CalendarPage) -> Self {
        let (first, last) = layout::days(&occurrence, &page.zone);
        let bar = layout::is_bar(&occurrence);
        // A party until two in the morning belongs to the evening it starts.
        Self { last: if bar { last } else { first }, first, bar, occurrence }
    }
}

fn week(
    page: &CalendarPage,
    start: Date,
    (top, bottom): (bool, bool),
    items: &[Item],
    lanes: usize,
    tints: &Tints,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let bars = layout::bars(items.iter().enumerate().map(|(i, item)| (i, item.first, item.last)), start, 7);
    let (shown, more) = fit(bars, lanes);

    let mut row =
        div().relative().flex().flex_1().min_h_0().when(!top, |this| this.border_t_1().border_color(c.divider)).child(
            div()
                .flex_none()
                .w(px(WEEK_NUMBERS))
                .pt(px(9.))
                .text_center()
                .text_caption(&style)
                .text_size(px(10.5))
                .text_color(c.text_tertiary)
                .child(words::week_number(words::days_after(start, 3)).to_string()),
        );
    for column in 0..7 {
        row = row.child({
            let cell = day_cell(page, words::days_after(start, column), cx);
            let radius = style.metrics.card_radius;
            // Nothing shows outside the round corners of the glass.
            cell.when(top && column == 6, |this| this.rounded_tr(radius))
                .when(bottom && column == 6, |this| this.rounded_br(radius))
        });
    }
    let mut over = div().absolute().top_0().bottom_0().left(px(WEEK_NUMBERS)).right_0();
    for bar in shown {
        let item = &items[bar.index];
        over = over.child(
            div()
                .absolute()
                .top(px(TOP + bar.lane as f32 * LANE))
                .h(px(LANE - 2.))
                .left(relative(bar.from as f32 / 7.))
                .w(relative((bar.to - bar.from + 1) as f32 / 7.))
                .pl(px(if bar.continues_before { 0. } else { 4. }))
                .pr(px(if bar.continues_after { 0. } else { 4. }))
                .child(chip(page, &item.occurrence, item.bar, &bar, tints, start, cx)),
        );
    }
    for (column, hidden) in more.into_iter().enumerate().filter(|(_, hidden)| !hidden.is_empty()) {
        let day = words::days_after(start, column as i32);
        // Without room for a single name, the colors still say how full a day is and of what.
        let dots = hidden.iter().take(MOST_DOTS).map(|index| {
            let tint = tints.of(&items[*index].occurrence, cx);
            div().flex_none().size(px(7.)).rounded_full().bg(tint.solid)
        });
        let dots: Vec<_> = if lanes == 1 { dots.collect() } else { vec![] };
        over = over.child(
            div()
                .absolute()
                .top(px(TOP + (lanes - 1) as f32 * LANE))
                .h(px(LANE - 2.))
                .left(relative(column as f32 / 7.))
                .w(relative(1. / 7.))
                .px(px(4.))
                .child(
                    div()
                        .id(SharedString::from(format!("more-{day}")))
                        .flex()
                        .items_center()
                        .h_full()
                        .px(px(7.))
                        .rounded(px(4.))
                        .text_caption(&style)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(|this| this.bg(c.subtle_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_day(day, cx);
                        }))
                        .gap(px(4.))
                        .when(dots.is_empty(), |this| this.child(format!("{} more", hidden.len())))
                        .children(dots),
                ),
        );
    }
    row.child(over).into_any_element()
}

/// Which bars there is room for, and the items that are left out on each day.
fn fit(bars: Vec<Bar>, lanes: usize) -> (Vec<Bar>, [Vec<usize>; 7]) {
    let mut full = [false; 7];
    for bar in bars.iter().filter(|bar| bar.lane >= lanes) {
        full[bar.from..=bar.to].fill(true);
    }
    let mut more: [Vec<usize>; 7] = Default::default();
    let shown = bars.into_iter().filter(|bar| {
        // The last lane of a day that is too full says how many more there are.
        let fits = bar.lane + 1 < lanes || (bar.lane < lanes && !full[bar.from..=bar.to].contains(&true));
        if !fits {
            more[bar.from..=bar.to].iter_mut().for_each(|hidden| hidden.push(bar.index));
        }
        fits
    });
    (shown.collect(), more)
}

fn day_cell(page: &CalendarPage, day: Date, cx: &mut Context<CalendarPage>) -> gpui_kit::Stateful<gpui_kit::Div> {
    let style = cx.style();
    let c = &style.colors;
    let is_today = day == page.today;
    let outside = day.month() != page.day.month();
    let weekend = matches!(day.weekday(), jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday);
    let words = if day.day() == 1 { day.strftime("%-d %b").to_string() } else { day.day().to_string() };
    let color = match (is_today, outside) {
        (true, _) => c.on_accent,
        (_, true) => c.text_disabled,
        _ => c.text,
    };
    let highlight = c.accent.opacity(0.14);
    let moon = page.sky.on(day, &page.zone, cx).moon;
    let (lit, unlit) = crate::tint::moon(&style);
    div()
        .id(SharedString::from(format!("day-{day}")))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .border_l_1()
        .border_color(c.divider)
        .when(weekend || outside, |this| this.bg(c.subtle_pressed.opacity(0.6)))
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(cx.listener(move |this, _, window, cx| this.new_event(day.at(9, 0, 0, 0), true, window, cx)))
        .drag_over::<Dragged>(move |this, _, _, _| this.bg(highlight))
        .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
            let time = this.zone.to_datetime(dragged.0.starts_at).time();
            this.move_to(&dragged.0, day.to_datetime(time), window, cx);
        }))
        .children(moon.notable.then(|| {
            div()
                .id("moon")
                .absolute()
                .top(px(9.))
                .right(px(8.))
                .tooltip(move |window, cx| Tooltip::new(moon.name()).build(window, cx))
                .child(moon.draw(px(14.), lit, unlit))
        }))
        .child(
            div()
                .id("number")
                .flex()
                .items_center()
                .justify_center()
                .h(px(22.))
                .min_w(px(22.))
                .mt(px(5.))
                .ml(px(5.))
                .px(px(5.))
                .w_auto()
                .flex_none()
                .max_w(px(48.))
                .rounded_full()
                .when(words.len() > 2, |this| this.w(px(42.)).px_0())
                .when(words.len() <= 2, |this| this.w(px(22.)).px_0())
                .text_body(&style)
                .text_size(px(13.))
                .text_color(color)
                .when(is_today, |this| this.bg(c.accent).font_weight(gpui_kit::FontWeight::SEMIBOLD))
                .when(!is_today, |this| this.hover(|this| this.bg(c.subtle_hover)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_day(day, cx);
                }))
                .child(words),
        )
}

/// One event in the month: filled if it takes whole days, otherwise its time with a dot in front.
fn chip(
    page: &CalendarPage,
    occurrence: &Occurrence,
    is_bar: bool,
    bar: &Bar,
    tints: &Tints,
    week: Date,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let over = page.zone.to_datetime(occurrence.ends_at) <= page.now;
    let tint = tints.of(occurrence, cx);
    let tint = if over { tint.faded(&style) } else { tint };
    let radius = px(if style.metrics.control_radius > px(6.) { 6. } else { 4. });
    let element = event(("event", bar.index), page, occurrence, tint, cx)
        .id(SharedString::from(format!("event-{week}-{}", bar.index)))
        .flex()
        .items_center()
        .gap(px(6.))
        .size_full()
        .pl(px(7.))
        .pr(px(3.))
        .overflow_hidden()
        .text_caption(&style)
        .when(!bar.continues_before, |this| this.rounded_l(radius))
        .when(!bar.continues_after, |this| this.rounded_r(radius));
    if is_bar {
        return element
            .bg(tint.solid)
            .text_color(tint.on_solid)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .hover(|this| this.opacity(0.88))
            .shadow_xs()
            .child(div().overflow_hidden().whitespace_nowrap().child(occurrence.title.clone()))
            .into_any_element();
    }
    let time = region().time(page.zone.to_datetime(occurrence.starts_at).time());
    element
        .relative()
        .pl(px(9.))
        .bg(tint.soft)
        .hover(|this| this.bg(tint.soft_hover))
        .text_color(tint.text)
        .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(tint.solid))
        .child(
            div()
                .flex_1()
                .min_w_0()
                // Without dots, which would take the place of two letters.
                .overflow_hidden()
                .whitespace_nowrap()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(occurrence.title.clone()),
        )
        .when(page.room.get().0 / 7. > ROOM_FOR_TIMES, |this| {
            this.child(div().flex_none().text_size(px(11.)).opacity(0.75).child(time))
        })
        .into_any_element()
}

/// What every drawing of an event does: open with a click, and move by dragging.
pub fn event(
    id: impl Into<gpui_kit::ElementId>,
    page: &CalendarPage,
    occurrence: &Occurrence,
    tint: Tint,
    cx: &mut Context<CalendarPage>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let opened = occurrence.clone();
    let title = SharedString::from(occurrence.title.clone());
    div()
        .id(id)
        .aria_label(title.clone())
        .cursor_pointer()
        .when(occurrence.status == EventStatus::Cancelled, |this| this.line_through())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open(&opened, window, cx);
        }))
        .when(page.is_editable(occurrence), |this| {
            this.on_drag(Dragged(occurrence.clone()), move |_, _, _, cx: &mut App| {
                let title = title.clone();
                cx.new(|_| Ghost { title, tint })
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_days_say_how_many_more() {
        let bar = |lane, from, to| Bar { index: 0, lane, from, to, continues_before: false, continues_after: false };
        let (shown, more) = fit(vec![bar(0, 0, 6), bar(1, 0, 1), bar(2, 0, 0), bar(1, 3, 3)], 2);
        // The one over two days had the last lane, which the first day needs for its count.
        assert_eq!(shown, [bar(0, 0, 6), bar(1, 3, 3)]);
        assert_eq!(more.map(|hidden| hidden.len()), [2, 1, 0, 0, 0, 0, 0]);
    }
}
