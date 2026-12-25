use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Window, div, px,
    relative,
};
use hub_client::protocol::calendar::{EventStatus, Occurrence};
use hub_files_ui::Fill;
use hub_ui::{ActiveStyle, Settling, StyledText, high, pt, region, wide};
use jiff::civil::Date;

use crate::{
    drag::{Dragged, Ghost, grab_in_days},
    layout::{self, Bar},
    marks::{GAP, marks},
    page::{CalendarPage, Tints},
    photos::{LEAST, NUMBER, behind, beside, collage},
    tasks::{circle, done, faces},
    tint::Tint,
    words,
};

/// How far down the first event of a day is, and how far apart they are.
fn top() -> f32 {
    high(31.).into()
}

fn lane() -> f32 {
    high(22.).into()
}

/// Between a day and what is in it.
const EDGE: f32 = 4.;

fn week_numbers() -> f32 {
    wide(26.).into()
}

fn names_high() -> f32 {
    high(26.).into()
}

/// A day has to be this wide to show times next to the names.
fn room_for_times() -> f32 {
    pt(128.).into()
}

fn room_for_names() -> f32 {
    pt(104.).into()
}

/// And from here on also who does something.
pub fn room_for_faces() -> f32 {
    pt(132.).into()
}

/// In a day that has no room for names at all.
const MOST_DOTS: usize = 6;

pub fn draw(page: &CalendarPage, window: &mut Window, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let first = region().first_weekday;
    let weeks = layout::month_weeks(page.day, first);
    let height = (page.room.get().1 - names_high() - 2.) / weeks.len() as f32;
    let lanes = ((height - top() - 1.) / lane()).floor().max(1.) as usize;

    let mut items: Vec<Item> = page.visible().into_iter().map(|occurrence| Item::new(occurrence, page)).collect();
    // Things to do after the events, and those that are done last. Before them bars first and the longest of them on top, then everything with a time.
    items.sort_by_key(|item| {
        (done(&item.occurrence), !item.bar, item.first, std::cmp::Reverse(item.last), item.occurrence.starts_at)
    });
    let shown = || items.iter().map(|item| &item.occurrence);
    let keys = layout::keys(shown());
    let spots = page.settling(shown(), &keys, window, cx);
    let tints = page.tints(cx);

    // The longest name, Wednesday, or the same three letters for all of them.
    let names = if page.room.get().0 / 7. > room_for_names() { "%A" } else { "%a" };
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
                .items_center()
                .h(px(names_high()))
                .pl(px(week_numbers()))
                .text_caption(&style)
                .children(names.collect::<Vec<_>>()),
        )
        .child(
            div().flex().flex_col().flex_1().min_h_0().overflow_hidden().relative().children(
                weeks
                    .iter()
                    .map(|start| week(page, *start, (&items, &keys, &spots), (height, lanes), &tints, window, cx))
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
    (items, keys, spots): (&[Item], &[u64], &Settling),
    (height, lanes): (f32, usize),
    tints: &Tints,
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let bars = layout::bars(items.iter().enumerate().map(|(i, item)| (i, item.first, item.last)), start, 7);
    let (shown, more) = fit(bars, lanes);

    let mut row = div().relative().flex().flex_1().min_h_0().border_t_1().border_color(c.divider).child(
        div()
            .flex_none()
            .w(px(week_numbers()))
            .pt(px(9.))
            .text_center()
            .text_fine(&style)
            .text_color(c.text_tertiary)
            .child(words::week_number(words::days_after(start, 3)).to_string()),
    );
    // Without the lines around it.
    let size = (day_width(page) - 1., height - 1.);
    for column in 0..7 {
        let bars = shown.iter().filter(|bar| (bar.from..=bar.to).contains(&column)).map(|bar| bar.lane + 1);
        let taken = if more[column].is_empty() { bars.max().unwrap_or(0) } else { lanes };
        row = row.child(day_cell(page, words::days_after(start, column as i32), taken, size, window, cx));
    }
    let mut over = div().absolute().top_0().bottom_0().left(px(week_numbers())).right_0();
    for bar in shown {
        let item = &items[bar.index];
        // The part in the next week is another one.
        let part = if bar.continues_before { u64::from(start.day_of_year().unsigned_abs()) << 40 } else { 0 };
        over = over.child(
            div()
                .absolute()
                .top(px(top() + bar.lane as f32 * lane()))
                .h(px(lane() - 2.))
                .left(relative(bar.from as f32 / 7.))
                .w(relative((bar.to - bar.from + 1) as f32 / 7.))
                .pl(px(if bar.continues_before { 0. } else { 4. }))
                .pr(px(if bar.continues_after { 0. } else { 4. }))
                .child(spots.item(
                    keys[bar.index] ^ part,
                    (start, bar.lane, bar.from),
                    chip(page, &item.occurrence, item.bar, &bar, tints, start, cx),
                )),
        );
    }
    for (column, hidden) in more.into_iter().enumerate().filter(|(_, hidden)| !hidden.is_empty()) {
        let day = words::days_after(start, column as i32);
        // Without room for a single name, the colors still say how full a day is and of what.
        let dots = hidden.iter().take(MOST_DOTS).map(|index| {
            let occurrence = &items[*index].occurrence;
            match page.icon(occurrence, 12.) {
                Some(icon) => icon.into_any_element(),
                None => {
                    let dot = div().flex_none().size(px(7.)).rounded_full();
                    dot.bg(tints.of(occurrence, cx).solid).into_any_element()
                }
            }
        });
        let dots: Vec<_> = if lanes == 1 { dots.collect() } else { vec![] };
        over = over.child(
            div()
                .absolute()
                .top(px(top() + (lanes - 1) as f32 * lane()))
                .h(px(lane() - 2.))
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

fn day_width(page: &CalendarPage) -> f32 {
    (page.room.get().0 - week_numbers()) / 7.
}

fn day_cell(
    page: &CalendarPage,
    day: Date,
    // How many lanes are taken by events.
    taken: usize,
    (width, height): (f32, f32),
    window: &mut Window,
    cx: &mut Context<CalendarPage>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let style = cx.style();
    let c = &style.colors;
    let is_today = day == page.today;
    let outside = day.month() != page.day.month();
    let weekend = matches!(day.weekday(), jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday);
    let words = if day.day() == 1 { day.strftime("%-d %b").to_string() } else { day.day().to_string() };
    let photos = page.photos(day);
    let on_photo = photos.is_some() && taken == 0;
    // Events come first, and photos get what they leave free.
    let below = top() + taken as f32 * lane() + 1.;
    let free = height - below - EDGE;
    let is_full = taken > 0 && free < LEAST;
    let color = match (is_today, outside) {
        (true, _) => c.on_accent,
        _ if on_photo => gpui_kit::white(),
        (_, true) => c.text_disabled,
        _ => c.text,
    };
    let highlight = c.selected;
    // Beside the number and the moon.
    let number = pt(if words.len() > 2 { 42. } else { 22. });
    let room = day_width(page) - number.as_f32() - 41.;
    let room = if photos.is_some() && is_full { room - 28. } else { room };
    let with_number = is_full && room > NUMBER - 10.;
    let room = if photos.as_ref().is_some_and(|photos| with_number && photos.count > 1) { room - NUMBER } else { room };
    let marks = marks(page, day, 16., room, on_photo, cx);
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
        .when(day == page.day && !is_today, |this| this.bg(c.selected))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| match event.click_count() {
            2 => this.new_event(day.at(9, 0, 0, 0), true, window, cx),
            _ => this.go(day, cx),
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.empty_menu(day.at(9, 0, 0, 0), true, event.position, window, cx);
            }),
        )
        .drag_over::<Dragged>(move |this, _, _, _| this.bg(highlight))
        .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
            this.dropped.set(Some((dragged.occurrence.clone(), Some(window.mouse_position()))));
            this.move_to(&dragged.occurrence, dragged.start_on(day, &this.zone), window, cx);
        }))
        .children(photos.map(|photos| {
            let shown = if taken == 0 {
                behind(page, day, &photos, (width, height), window, cx)
            } else if is_full {
                beside(page, day, &photos, number.as_f32() + 10., with_number, window, cx)
            } else {
                let size = (width - 2. * EDGE, free);
                let photos = collage(page, day, &photos, size, Fill::Height, window, cx);
                photos.absolute().left(px(EDGE)).top(px(below)).into_any_element()
            };
            // A day of another month steps back, together with its photos.
            div().absolute().inset_0().when(outside, |this| this.opacity(0.5)).child(shown)
        }))
        .child(
            div()
                .absolute()
                .top(px(5.))
                .right(px(8.))
                .h(pt(22.))
                .flex()
                .items_center()
                .gap(px(GAP))
                .children(marks)
                .children(moon.notable.then(|| {
                    div()
                        .id("moon")
                        .tooltip(move |window, cx| Tooltip::new(moon.name()).build(window, cx))
                        .child(moon.draw(px(14.), lit, unlit))
                })),
        )
        .child(
            div()
                .id("number")
                .flex()
                .items_center()
                .justify_center()
                .h(pt(22.))
                .w(number)
                .mt(px(5.))
                .ml(px(5.))
                .rounded_full()
                .letters(style.metrics.caption)
                .text_color(color)
                .when(is_today, |this| this.bg(c.accent).font_weight(gpui_kit::FontWeight::SEMIBOLD))
                .when(!is_today, |this| this.hover(|this| this.bg(c.subtle_hover)))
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
    let radius = px(4.);
    let (first, _) = layout::days(occurrence, &page.zone);
    let (drawn_from, width) = (words::days_after(week, bar.from as i32), day_width(page));
    let grab = move |at: Point<Pixels>| grab_in_days(first, drawn_from, at.x, width);
    let element = event("event", page, occurrence, tint, grab, cx)
        .flex()
        .items_center()
        .gap(px(5.))
        .size_full()
        .pl(px(7.))
        .pr(px(3.))
        .overflow_hidden()
        .text_caption(&style)
        .when(!bar.continues_before, |this| this.rounded_l(radius))
        .when(!bar.continues_after, |this| this.rounded_r(radius));
    if let Some(done) = done(occurrence) {
        let c = &style.colors;
        // Late is not over.
        let tint = if done { tints.of(occurrence, cx).faded(&style) } else { tints.of(occurrence, cx) };
        return element
            .hover(|this| this.bg(c.subtle_hover))
            .text_color(if done { c.text_tertiary } else { c.text })
            .children(circle(occurrence, 13., tints.of(occurrence, cx), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(done, |this| this.line_through())
                    .child(occurrence.title.clone()),
            )
            .when(page.room.get().0 / 7. > room_for_faces(), |this| this.children(faces(page, occurrence, 16.)))
            .into_any_element();
    }
    let icon = page.icon(occurrence, 14.).map(|icon| icon.when(over, |this| this.opacity(0.6)));
    if is_bar {
        return element
            .children(icon)
            .bg(tint.solid)
            .text_color(tint.on_solid)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .hover(|this| this.opacity(0.88))
            .shadow_xs()
            .child(crate::tint::name(&occurrence.title))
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
        .children(icon)
        .child(crate::tint::name(&occurrence.title).font_weight(gpui_kit::FontWeight::MEDIUM))
        .when(page.room.get().0 / 7. > room_for_times(), |this| {
            this.child(div().flex_none().text_fine(&style).opacity(0.85).child(time))
        })
        .into_any_element()
}

/// What every drawing of an event does: open with a click, and move by dragging. `grab` says how many minutes after the
/// start of the event a place in the drawing is.
pub fn event(
    id: impl Into<gpui_kit::ElementId>,
    page: &CalendarPage,
    occurrence: &Occurrence,
    tint: Tint,
    grab: impl Fn(Point<Pixels>) -> i64 + 'static,
    cx: &mut Context<CalendarPage>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let (opened, with_menu) = (occurrence.clone(), occurrence.clone());
    let title = SharedString::from(occurrence.title.clone());
    let icon = occurrence.icon.clone().or_else(|| page.calendar(occurrence.calendar)?.details.icon.clone());
    div()
        .id(id)
        .aria_label(title.clone())
        .when(occurrence.status == EventStatus::Cancelled, |this| this.line_through())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open(&opened, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.event_menu(&with_menu, event.position, window, cx);
            }),
        )
        .when(page.is_editable(occurrence) || occurrence.to_move.is_some(), |this| {
            let (down, moved) = (page.pressed.clone(), page.pressed.clone());
            let page = cx.weak_entity();
            this.capture_any_mouse_down(move |event, _, _| down.set(event.position)).on_drag(
                Dragged::new(occurrence.clone()),
                move |dragged, at, window, cx: &mut App| {
                    // The pointer has already moved a bit by now.
                    dragged.grabbed(grab(at - (window.mouse_position() - moved.get())));
                    let (title, icon) = (title.clone(), icon.clone().map(Into::into));
                    cx.new(|_| Ghost { title, icon, tint, page: page.clone() })
                },
            )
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
