use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Stateful, Window,
    div, px, relative,
};
use hub_client::protocol::calendar::{EventStatus, Occurrence, When};
use hub_ui::{
    ActiveStyle, Button, Icon, Reachable, Scrolls, Settles, Settling, StyledText, daylight::Daylight, high, pt, region,
};
use hub_views::calendar::{
    ahead::done,
    moving::{Pull, minute},
    page::View,
};
use jiff::{
    SpanRelativeTo, Unit,
    civil::{Date, Time},
};

use crate::{
    drag::{self, Dragged, grab_in_days},
    layout::{self, Block},
    marks::marks,
    month::{event, room_for_doers},
    page::{CalendarPage, Tints},
    photos::{row, share, strip},
    pull,
    tasks::{circle, names},
    words,
    world::WorldPlaces,
};

/// The height of an hour.
pub fn hour_high() -> f32 {
    pt(48.).into()
}

/// The room for the hours, and for the time now, which can be `12:39 pm`.
pub fn hours_wide() -> f32 {
    pt(if region().clock_24 { 56. } else { 72. }).into()
}

/// The same for a place elsewhere, where a full hour here can be `12:30 pm`.
fn elsewhere_wide() -> f32 {
    pt(if region().clock_24 { 54. } else { 72. }).into()
}

/// A day has to be this wide to show from when to when something is.
fn room_for_ends() -> f32 {
    pt(130.).into()
}

fn lane() -> f32 {
    high(25.).into()
}

/// One day or a week, with its hours.
pub fn draw(page: &CalendarPage, window: &mut Window, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (from, to) = page.range();
    let count = (to - from).get_days() as usize;
    let mut visible = page.visible();
    if let Some(pull) = &page.pull {
        pull.show(&mut visible, &page.zone);
    }
    let tints = page.tints(cx);
    let keys = layout::keys(&visible);
    let spots = page.settling(&visible, &keys, window, cx);

    let mut long: Vec<(usize, Date, Date)> = visible
        .iter()
        .enumerate()
        .filter(|(_, occurrence)| layout::is_bar(occurrence))
        .map(|(index, occurrence)| {
            let (first, last) = layout::days(occurrence, &page.zone);
            (index, first, last)
        })
        .collect();
    long.sort_by_key(|(index, first, last)| (done(&visible[*index]), *first, std::cmp::Reverse(*last)));
    let bars = layout::bars(long, from, count);
    let lanes = bars.iter().map(|bar| bar.lane + 1).max().unwrap_or(0).min(6);

    let days: Vec<Date> = (0..count).map(|day| words::days_after(from, day as i32)).collect();
    let left = px(labels(page));
    let photos = match page.view {
        View::Day => {
            let size = (page.room.get().0 - labels(page) - 20., share(page, 0.14, 96., 200.));
            strip(page, from, size, window, cx).map(|it| div().pl(px(10.)).pb(px(8.)).child(it).into_any_element())
        }
        _ => row(page, &days, (page.room.get().0 - labels(page)) / count as f32, window, cx),
    };
    let photos = photos.map(|photos| div().flex_none().ml(left).child(photos));
    let mut strip = div().relative().flex().flex_none().ml(px(labels(page))).h(px(lanes as f32 * lane() + 10.));
    for day in &days {
        strip = strip.child(whole_day(page, *day, cx));
    }
    for bar in bars.iter().filter(|bar| bar.lane < lanes) {
        let occurrence = &visible[bar.index];
        let tint = tints.of(occurrence, cx);
        let radius = px(lane());
        let (first, _) = layout::days(occurrence, &page.zone);
        let (drawn_from, width) = (days[bar.from], (page.room.get().0 - labels(page)) / count as f32);
        let grab = move |at: Point<Pixels>| grab_in_days(first, drawn_from, at.x, width);
        strip = strip.child(
            div()
                .absolute()
                .top(px(4. + bar.lane as f32 * lane()))
                .h(px(lane() - 3.))
                .left(relative(bar.from as f32 / count as f32))
                .w(relative((bar.to - bar.from + 1) as f32 / count as f32))
                .pl(px(if bar.continues_before { 0. } else { 3. }))
                .pr(px(if bar.continues_after { 0. } else { 3. }))
                .child(spots.item(
                    keys[bar.index],
                    (bar.lane, bar.from),
                    if let Some(done) = done(occurrence) {
                        let tint = if done { tint.faded(&style) } else { tint };
                        let title = div().flex_1().min_w_0().truncate().when(done, |this| this.line_through());
                        event("whole", page, occurrence, tint, grab, cx)
                            .flex()
                            .items_center()
                            .size_full()
                            .px(px(6.))
                            .gap(px(6.))
                            .rounded(radius)
                            .hover(|this| this.bg(c.subtle_hover))
                            .text_caption(&style)
                            .text_color(if done { c.text_tertiary } else { c.text })
                            .children(circle(occurrence, 14., tints.of(occurrence, cx), cx))
                            .child(title.child(occurrence.title.clone()))
                            .when(width > room_for_doers(), |this| this.children(names(page, occurrence, cx)))
                    } else {
                        event("whole", page, occurrence, tint, grab, cx)
                            .flex()
                            .items_center()
                            .size_full()
                            .px(px(8.))
                            .when(!bar.continues_before, |this| this.rounded_l(radius))
                            .when(!bar.continues_after, |this| this.rounded_r(radius))
                            .bg(tint.whole)
                            .hover(|this| this.bg(tint.whole_hover))
                            .text_caption(&style)
                            .text_color(tint.text)
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .gap(px(5.))
                            .children(page.icon(occurrence, 14.))
                            .child(crate::tint::name(&occurrence.title))
                    },
                )),
        );
    }

    let shown_day = if from <= page.today && page.today < to { page.today } else { from };
    let light = page.sky.on(shown_day, &page.zone, cx);
    let elsewhere: Vec<_> =
        (0..page.elsewhere.len()).map(|index| hours_elsewhere(page, index, shown_day, cx)).collect();
    let mut grid = div()
        .relative()
        .flex()
        .flex_none()
        .w_full()
        .h(px(24. * hour_high()))
        .children(elsewhere)
        .child(hour_labels(page, &light, cx));
    for day in &days {
        grid = grid.child(column(page, *day, (&visible, &keys, &spots), &tints, cx));
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .relative()
        .child(
            div()
                .flex()
                .flex_none()
                .child(clocks(page, cx))
                .children(days.iter().map(|day| heading(page, *day, cx)).collect::<Vec<_>>()),
        )
        .children(photos)
        .child(strip.border_b_1().border_color(c.divider))
        .child(
            div()
                .id("hours")
                .flex_1()
                .min_h_0()
                .scrolls()
                .track_scroll(&page.hours)
                .child(drag::take(pull::follow(grid.id("pull"), cx), cx)),
        )
        .into_any_element()
}

/// How much of the page the hours take, with those of other places.
pub fn labels(page: &CalendarPage) -> f32 {
    hours_wide() + page.elsewhere.len() as f32 * elsewhere_wide()
}

/// Whose hours are below: the other places with the time there, and the way to choose them.
fn clocks(page: &CalendarPage, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let now = page.zone.to_timestamp(page.now).unwrap_or_default();
    let places = page.elsewhere.iter().map(|place| {
        let there = place.zone.to_datetime(now);
        let words = SharedString::from(format!("{}: {}", place.name, place.ahead(now, &page.zone)));
        div()
            .id(SharedString::from(format!("clock-{}", place.id)))
            .flex()
            .flex_col()
            .justify_end()
            .items_end()
            .flex_none()
            .w(px(elsewhere_wide()))
            .pl(px(6.))
            .pr(px(4.))
            .pb(px(7.))
            .hover(|this| this.bg(c.subtle_hover))
            .as_button(words.clone(), cx)
            .on_click(cx.listener(|this, _, window, cx| WorldPlaces::open(this.weather_places(), window, cx)))
            .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            .child(div().max_w_full().truncate().text_caption(&style).child(place.name.clone()))
            .child(div().text_caption(&style).text_color(c.text).child(region().time(there.time())))
    });
    let places: Vec<_> = places.collect();
    let world = Button::icon_only("world", Icon::Globe, "World clock")
        .on_click(cx.listener(|this, _, window, cx| WorldPlaces::open(this.weather_places(), window, cx)));
    div()
        .flex()
        .flex_none()
        .w(px(labels(page)))
        .children(places)
        .child(
            div().flex().flex_none().items_end().justify_end().w(px(hours_wide())).pr(px(4.)).pb(px(3.)).child(world),
        )
        .into_any_element()
}

/// The hours of a day here, the way they are called somewhere else.
fn hours_elsewhere(page: &CalendarPage, index: usize, day: Date, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let place = &page.elsewhere[index];
    let there = |time: Time| {
        let moment = page.zone.to_timestamp(day.to_datetime(time)).unwrap_or_default();
        place.zone.to_datetime(moment)
    };
    let light = page.sky.at(place.place, day, &page.zone);
    let hours = (1..24).map(|hour| {
        let time = there(Time::constant(hour, 0, 0, 0));
        // Most people are asleep then, wherever they are.
        let is_late = !(7..22).contains(&time.hour());
        div()
            .absolute()
            .top(px(hour as f32 * hour_high() - 8.))
            .right(px(16.))
            .whitespace_nowrap()
            .text_fine(&style)
            .text_color(c.text_secondary)
            .when(is_late, |this| this.text_color(c.text_tertiary))
            .child(region().time(time.time()))
    });
    let told = |time: Time| format!("{} in {}", region().time(there(time).time()), place.name);
    let page_color = crate::tint::page(style.dark);
    div()
        .relative()
        .flex_none()
        .w(px(elsewhere_wide()))
        .h_full()
        .border_r_1()
        .border_color(c.divider)
        .child(div().absolute().top_0().bottom_0().right(px(4.)).child(light.ribbon(
            index + 1,
            style.dark,
            page_color,
            told,
        )))
        .children(hours.collect::<Vec<_>>())
        .into_any_element()
}

fn heading(page: &CalendarPage, day: Date, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let is_today = day == page.today;
    let alone = page.view == View::Day;
    let light = page.sky.on(day, &page.zone, cx);
    let (lit, unlit) = crate::tint::moon(&style);
    // Sat 26, in one line, and today with a circle around its number.
    let name = div().text_color(c.text).child(day.strftime(if alone { "%A" } else { "%a" }).to_string());
    let number = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(pt(26.))
        .rounded_full()
        .map(|this| match is_today {
            true => this.w(pt(26.)).bg(c.today).text_color(c.on_today).font_weight(gpui_kit::FontWeight::MEDIUM),
            false => this.text_color(c.text),
        })
        .child(day.day().to_string());
    let date =
        div().flex().flex_none().items_center().gap(px(5.)).letters(style.metrics.subtitle).child(name).child(number);
    let moon = light.moon.draw(px(13.), lit, unlit);
    let heading = div()
        .id(SharedString::from(format!("heading-{day}")))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(9.))
        .pt(px(4.))
        .pb(px(6.));
    if alone {
        let mut facts = Vec::new();
        if let (Some(rise), Some(set)) = (light.rise, light.set) {
            facts.push(format!("Sunrise {}, sunset {}", region().time(rise), region().time(set)));
        }
        facts.push(light.moon.name().to_owned());
        let facts = facts.join("  \u{b7}  ");
        // The weather matters more than the moon. This is what the hours and the date leave for both.
        let room = page.room.get().0 - pt(290.).as_f32();
        let width = |facts: &String| facts.chars().count() as f32 * pt(6.6).as_f32();
        let facts = Some(facts).filter(|facts| width(facts) + 200. < room);
        let room = room - facts.as_ref().map_or(0., width);
        return heading
            .px(px(10.))
            .child(date)
            .children(marks(page, day, 20., room, false, cx))
            .child(div().flex_1())
            .children(facts.map(|facts| div().text_caption(&style).child(facts)))
            .child(moon)
            .into_any_element();
    }
    let room = page.room.get().0 / 7. - 13. - 9. - 12.;
    let below = div().flex().flex_none().items_center().justify_center().h(high(20.)).gap(px(9.));
    heading
        .flex_col()
        .gap(px(0.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(cx.listener(move |this, _, _, cx| this.open_day(day, cx)))
        .child(date)
        .child(below.children(marks(page, day, 16., room, false, cx)).child(moon))
        .into_any_element()
}

/// Where whole days are, above the hours.
fn whole_day(page: &CalendarPage, day: Date, cx: &mut Context<CalendarPage>) -> AnyElement {
    let c = cx.style().colors.clone();
    let highlight = c.selected;
    div()
        .id(SharedString::from(format!("whole-{day}")))
        .flex_1()
        .h_full()
        .border_l_1()
        .border_color(c.divider)
        .hover(|this| this.bg(c.subtle_hover))
        .announced(format!("All day, {}", words::day(day, page.today)))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if event.click_count() == 2 {
                this.new_event(day.at(9, 0, 0, 0), true, window, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.empty_menu(day.at(9, 0, 0, 0), true, event.position, window, cx);
            }),
        )
        .drag_over::<Dragged>(move |this, _, _, _| this.bg(highlight))
        .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
            let occurrence = &dragged.occurrence;
            if layout::is_bar(occurrence) {
                this.move_to(occurrence, dragged.start_on(day, &this.zone), window, cx);
            } else {
                // Up here there are no hours, so it takes the whole day.
                this.change_when(occurrence, When::Days { first: day, last: day }, window, cx);
            }
        }))
        .into_any_element()
}

/// The hours, with the light of that day next to them.
fn hour_labels(page: &CalendarPage, light: &Daylight, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let now = f32::from(page.now.hour()) + f32::from(page.now.minute()) / 60.;
    let shows_today = page.range().0 <= page.today && page.today < page.range().1;
    div()
        .relative()
        .flex_none()
        .w(px(hours_wide()))
        .h_full()
        .child(div().absolute().top_0().bottom_0().right(px(4.)).child(light.ribbon(
            0,
            style.dark,
            crate::tint::page(style.dark),
            |time| region().time(time),
        )))
        .children(
            (1..24)
                .map(|hour| {
                    // Out of the way of the current time.
                    let hidden = shows_today && (now - hour as f32).abs() < 0.28;
                    div()
                        .absolute()
                        .top(px(hour as f32 * hour_high() - 8.))
                        .right(px(16.))
                        .text_fine(&style)
                        .text_color(style.colors.text_secondary)
                        .when(hidden, |this| this.invisible())
                        .child(region().time(Time::constant(hour, 0, 0, 0)))
                })
                .collect::<Vec<_>>(),
        )
        .when(shows_today, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(now * hour_high() - 9.))
                    .right(px(11.))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded_full()
                    // Some times are a little wider than the hours, such as 09:09.
                    .whitespace_nowrap()
                    .bg(style.colors.today)
                    .text_fine(&style)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(style.colors.on_today)
                    .child(region().time(page.now.time())),
            )
        })
        .into_any_element()
}

fn column(
    page: &CalendarPage,
    day: Date,
    (visible, keys, spots): (&[Occurrence], &[u64], &Settling),
    tints: &Tints,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let weekend = matches!(day.weekday(), jiff::civil::Weekday::Saturday | jiff::civil::Weekday::Sunday);
    let night = gpui_kit::rgb(if style.dark { 0x05070f } else { 0x2b3a86 });
    let night = gpui_kit::Hsla::from(night).opacity(if style.dark { 0.22 } else { 0.05 });
    let slots = (0..48).map(|half: i8| {
        let time = day.at(half / 2, half % 2 * 30, 0, 0);
        div()
            .id(("slot", half as usize))
            // Each on its own, because heights that are rounded to pixels add up to something else.
            .absolute()
            .top(relative(f32::from(half) / 48.))
            .h(relative(1. / 48.))
            .left_0()
            .right_0()
            // Much fainter than the lines between the days, as on a Mac.
            .when(half % 2 == 0 && half > 0, |this| this.border_t_1().border_color(c.divider.opacity(0.5)))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.new_event(time, false, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.empty_menu(time, false, event.position, window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, _| this.pull = Some(Pull::new_event(time))))
            .into_any_element()
    });
    let slots: Vec<AnyElement> = slots.collect();
    let blocks = layout::blocks(visible.iter().enumerate(), day, &page.zone);
    let blocks: Vec<AnyElement> = blocks
        .into_iter()
        .map(|block| {
            let (occurrence, key) = (&visible[block.index], keys[block.index]);
            let (first, _) = layout::days(occurrence, &page.zone);
            // The part on the next day is another one.
            let part = u64::from((day - first).get_days().unsigned_abs()) << 40;
            let spot = [block.top, block.left, block.width].map(|share| (share * 10_000.) as u32);
            let settles = |drawn| spots.item(key ^ part, (day, spot), drawn);
            draw_block(page, day, occurrence, block, tints, settles, cx)
        })
        .collect();
    let now = (f32::from(page.now.hour()) + f32::from(page.now.minute()) / 60.) * hour_high();

    div()
        .id(SharedString::from(format!("column-{day}")))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .border_l_1()
        .border_color(c.divider)
        .when(weekend, |this| this.bg(c.subtle_hover.opacity(0.4)))
        .child(page.sky.on(day, &page.zone, cx).shade(night))
        .children(slots)
        // Behind the events, so that it does not cross out their names.
        .when(day == page.today, |this| {
            this.child(div().absolute().top(px(now - 1.)).left_0().right_0().h(px(2.)).bg(c.today))
        })
        .child(div().absolute().top_0().bottom_0().left(px(2.)).right(px(8.)).children(blocks))
        .children(page.pull.as_ref().and_then(|pull| pull::draw(pull, day, cx)))
        // When it is let go somewhere else, nobody says so.
        .children(page.landing.as_ref().filter(|_| cx.has_active_drag()).and_then(|landing| landing.draw(day, cx)))
        .when(day == page.today, |this| {
            let dot = div().absolute().top(px(now - 5.)).left(px(-5.)).size(px(10.)).rounded_full().bg(c.today);
            this.child(dot)
        })
        .into_any_element()
}

/// About how wide a word in the name of an event is.
fn wide_as(word: &str) -> f32 {
    let of = |letter: char| match letter {
        'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | '.' | ',' | '\'' | '\u{2019}' => 4.8,
        'm' | 'w' | 'M' | 'W' => 11.6,
        _ if letter.is_uppercase() => 9.2,
        _ => 7.6,
    };
    word.chars().map(of).sum()
}

fn draw_block(
    page: &CalendarPage,
    day: Date,
    occurrence: &Occurrence,
    block: Block,
    tints: &Tints,
    settles: impl FnOnce(Stateful<Div>) -> Settles,
    cx: &mut Context<CalendarPage>,
) -> AnyElement {
    let style = cx.style();
    let over = page.zone.to_datetime(occurrence.ends_at) <= page.now;
    let tint = tints.of(occurrence, cx);
    let tint = if over { tint.faded(&style) } else { tint };
    let height = block.height * 24. * hour_high();
    let days = if page.view == View::Day { 1. } else { 7. };
    let whole_width = page.room.get().0 / days * block.width;
    let icon = page.icon(occurrence, 14.).map(|icon| icon.when(over, |this| this.opacity(0.6)));
    // Where there is hardly any room, the icon says more than the first letters of the name.
    let icon = match done(occurrence) {
        Some(_) => circle(occurrence, 14., tints.of(occurrence, cx), cx),
        None => icon.map(|icon| icon.mt(px(1.)).into_any_element()),
    };
    let only_icon = icon.is_some() && whole_width < 64.;
    let width = whole_width - if icon.is_some() && !only_icon { 19. } else { 0. };
    let wide = width > room_for_ends();
    // Words are never broken into pieces. In a narrow block the end of the line is cut off instead.
    let longest = occurrence.title.split_whitespace().map(wide_as).fold(0., f32::max);
    let words_fit = longest <= width - 26.;
    let one_line = height <= 62. || !words_fit;
    let name_fits_alone = occurrence.title.chars().count() as f32 * 7. < width - 30.;
    // Where it stands already says when it starts, so the name goes first when there is no room for both.
    let name_fits = occurrence.title.chars().count() as f32 * 7. < width - 84.;
    // An hour has room for two lines: a long name gets both.
    let name_only = height > 40. && height <= 62. && words_fit && !name_fits_alone;
    let one_line = one_line && !name_only;
    let pulled = page.pull.as_ref().is_some_and(|pull| pull.stretches(occurrence));
    let time = |moment| region().time(page.zone.to_datetime(moment).time());
    let tentative = occurrence.status == EventStatus::Tentative;
    let radius = px(4.);
    let until = pulled.then(|| {
        div()
            .absolute()
            .bottom(px(3.))
            .right(px(6.))
            .px(px(6.))
            .rounded_full()
            .whitespace_nowrap()
            .bg(tint.solid)
            .text_color(tint.on_solid)
            .text_fine(&style)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(time(occurrence.ends_at))
    });
    // What it says under the name, with a sign for what it is.
    let about = |sign: &'static str, words: String| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .text_fine(&style)
            .text_color(tint.text_quiet)
            .when(height > 40. && !only_icon, |this| this.child(Icon::Named(sign).size(px(11.)).flex_none()))
            .child(div().min_w_0().truncate().child(words))
    };
    let time = match height > 40. && wide {
        true => format!("{} to {}", time(occurrence.starts_at), time(occurrence.ends_at)),
        false => time(occurrence.starts_at),
    };
    let title = if one_line {
        // In a column it would grow downwards instead.
        crate::tint::name(&occurrence.title).when(height > 40., |this| this.flex_none())
    } else {
        // The last line that has room ends in dots, instead of being cut in half.
        let line = style.metrics.caption.line.as_f32();
        let lines = ((height - if name_only { 6. } else { 22. }) / line) as usize;
        div().min_w_0().text_ellipsis().line_clamp(lines.max(1)).child(occurrence.title.clone())
    };
    let title = title.letters(style.metrics.caption).font_weight(gpui_kit::FontWeight::SEMIBOLD);
    let start = page.zone.to_datetime(occurrence.starts_at);
    let top = minute(day, (block.top * 24. * 60.).round() as i64);
    let before = (top - start).total((Unit::Minute, SpanRelativeTo::days_are_24_hours())).unwrap_or_default() as i64;
    let grab = move |at: Point<Pixels>| before + (f32::from(at.y) / hour_high() * 60.) as i64;
    let drawn = event("block", page, occurrence, tint, grab, cx)
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(radius)
        .bg(tint.soft)
        .hover(|this| this.bg(tint.soft_hover))
        .when(tentative, |this| this.border_1().border_dashed().border_color(tint.plain))
        .text_color(tint.text)
        // As on a Mac, a thin line that keeps away from the edge.
        .child(div().absolute().left(px(3.)).top(px(3.)).bottom(px(3.)).w(px(2.)).rounded(px(1.)).bg(tint.plain))
        .child(
            div()
                .flex()
                .size_full()
                .pl(px(9.))
                .pr(px(6.))
                .when(height > 40., |this| this.flex_col().pt(px(5.)))
                .when(height <= 40., |this| this.items_center().gap(px(6.)))
                .child(match icon {
                    Some(icon) if only_icon => icon,
                    Some(icon) => div()
                        .flex()
                        .min_w_0()
                        // All of the width, or else the name ends before it has to.
                        .map(|this| if height > 40. { this.w_full() } else { this.flex_1() })
                        .gap(px(5.))
                        // In the middle of the first line.
                        .child(icon)
                        .child(title.flex_1())
                        .into_any_element(),
                    None => title.into_any_element(),
                })
                .when(width > 44. && !name_only && (height > 40. || name_fits), |this| this.child(about("clock", time)))
                .when(height > 78. && !occurrence.location.is_empty(), |this| {
                    this.child(about("map-pin", occurrence.location.clone()))
                }),
        )
        .children(until);
    // Only where it really ends, which can be on the next day.
    let ends_here = page.zone.to_datetime(occurrence.ends_at) <= words::days_after(day, 1).at(0, 0, 0, 0);
    let end = (ends_here && page.is_editable(occurrence)).then(|| {
        let pulled = occurrence.clone();
        div()
            .id(("end", block.index))
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(8.))
            .cursor_ns_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    // Not the event as a whole, which would move.
                    cx.stop_propagation();
                    this.focus_days(window, cx);
                    this.pull = Some(Pull::end_of(&pulled, day));
                }),
            )
    });
    div()
        .absolute()
        .top(relative(block.top))
        .h(relative(block.height))
        .left(relative(block.left))
        .w(relative(block.width))
        .p(px(1.))
        // A line around it in the color of the page, like the edge of a card.
        .when(block.on_top, |this| this.rounded(radius + px(1.)).bg(style.colors.flyout).p(px(1.5)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                // Nothing new begins here, but the keys of the calendar work from now on.
                cx.stop_propagation();
                this.focus_days(window, cx);
            }),
        )
        .child(settles(drawn))
        .children(end)
        .into_any_element()
}
