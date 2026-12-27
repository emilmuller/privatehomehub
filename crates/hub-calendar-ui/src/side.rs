use std::{collections::BTreeMap, rc::Rc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, Role, SharedString, Toggled, Window, div, px, relative,
    transparent_black,
};
use hub_app::{
    OtherHomes, ToShare, app_settings, audiences, faces, group_deeds, hide_shared, named_group, search_field, seen_by,
    seen_by_picture, share,
};
use hub_client::protocol::{
    Circle,
    calendar::{Calendar, CalendarContent},
    homes::CALENDARS,
};
use hub_ui::{
    ActiveStyle, Button, Edge, Icon, Picked, Picture, RightClickMenu, Scrolls, Side, StyledText, Tools, apart, high,
    in_order, list_folds, open_menu, pt, region, side, side_item, side_title, side_width,
};
use hub_views::calendar::page::View;
use jiff::{ToSpan, civil::Date};
use uuid::Uuid;

use crate::{layout, manage::CalendarEditor, page::CalendarPage, settings::CALENDAR_SETTINGS, tint::Tint, words};

/// For [`hub_ui::side_width`].
pub const NAME: &str = "calendar-panel";
pub const WIDTH: f32 = 236.;
/// Left and right of what is in it.
const PADDING: f32 = 8.;
/// September with its year goes next to the two buttons from here on.
fn room_for_month() -> f32 {
    pt(184.).into()
}

/// The panel on the left: a small month to get around quickly, and the calendars.
pub fn draw(window: &mut Window, cx: &mut Context<CalendarPage>) -> Side {
    let content = apart("side", (), window, cx, |page, (), window, cx| content(page, window, cx));
    side(NAME, Edge::Left, WIDTH, content, cx)
}

fn content(page: &CalendarPage, window: &Window, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let is_theirs = |calendar: &Calendar| matches!(calendar.details.content, CalendarContent::Shared { .. });
    let is_combined = |calendar: &Calendar| matches!(calendar.details.content, CalendarContent::Combined { .. });
    let sign = |icon: Icon| icon.size(px(14.)).flex_none().into_any_element();
    let mut groups: Vec<AnyElement> = Vec::new();
    // What each of them is called, and the menu of a group.
    let mut kinds: Vec<(SharedString, AnyElement, Option<AnyElement>, Option<Circle>, Vec<&Calendar>)> = Vec::new();
    for audience in audiences(cx) {
        let seen = page.calendars.iter().filter(|calendar| calendar.audience == audience);
        let seen = seen.filter(|calendar| !is_combined(calendar) && !is_theirs(calendar)).collect();
        let group = named_group(audience, cx).cloned();
        // Without a name of its own, it is already called after those in it.
        let faces = group.as_ref().and_then(|_| faces(audience, 14., style.colors.window, cx));
        let faces = faces.map(IntoElement::into_any_element);
        kinds.push((seen_by(audience, cx), seen_by_picture(audience, px(14.), cx), faces, group, seen));
    }
    let combined = page.calendars.iter().filter(|calendar| is_combined(calendar)).collect();
    kinds.push(("Combined".into(), sign(Icon::Eye), None, None, combined));
    // After our own, those of each home that shares some.
    let mut theirs: BTreeMap<(SharedString, Uuid), Vec<&Calendar>> = BTreeMap::new();
    for calendar in page.calendars.iter() {
        if let CalendarContent::Shared { home, .. } = calendar.details.content {
            theirs.entry((OtherHomes::name(home, cx), home)).or_default().push(calendar);
        }
    }
    kinds.extend(theirs.into_iter().map(|((name, _), list)| (name, sign(Icon::Named("homes")), None, None, list)));
    for (index, (name, icon, faces, group, list)) in kinds.into_iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        let rows = list.into_iter().map(|calendar| (calendar.id, row(page, calendar, cx)));
        let rows = in_order(name.clone(), px(1.), rows.collect::<Vec<_>>());
        groups.push(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .id(("kind", index))
                        .when_some(group, |this, group| this.right_click_menu(move |_, _| group_deeds(&group, false)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .pb(px(4.))
                        .text_caption(&style)
                        .child(icon)
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .children(faces),
                )
                .child(rows)
                .into_any_element(),
        );
    }
    let add = side_item("add-calendar", Icon::Add, "Add calendar", None, false, cx)
        .on_click(cx.listener(|this, _, window, cx| this.add_calendar(window, cx)));
    // Where it hangs under its name, it is never narrower than usual.
    let width = side_width(NAME, WIDTH, cx);
    let width = if list_folds(window, cx) { width.max(WIDTH) } else { width };
    let room = width - 2. * PADDING - 1.;
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(side_title("Calendar", Tools::new().tool(app_settings(CALENDAR_SETTINGS)), window, cx))
        .child(div().flex_none().px(px(10.)).pb(px(10.)).child(search_field(cx)))
        .child(
            div()
                .id("calendar-side")
                .flex_1()
                .min_h_0()
                .scrolls()
                .px(px(PADDING))
                .pt(px(2.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(small_month(page, room, cx))
                .children(groups),
        )
        // It stays in sight, however many calendars there are.
        .child(div().flex_none().px(px(PADDING)).py(px(8.)).child(add))
        .into_any_element()
}

/// `room` is how wide it can be.
fn small_month(page: &CalendarPage, room: f32, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let first = region().first_weekday;
    let start = layout::week_start(page.small, first);
    let (from, to) = page.range();
    let highlights = matches!(page.view, View::Week | View::Day | View::Family);
    let turn = |id, icon, name, by: i32| {
        Button::icon_only(id, icon, name).on_click(cx.listener(move |this, _, _, cx| {
            this.small = this.small.saturating_add(by.months());
            cx.notify();
        }))
    };
    let back = turn("small-back", Icon::ChevronLeft, "Previous month", -1);
    let on = turn("small-on", Icon::ChevronRight, "Next month", 1);
    let names = (0..7).map(|day| {
        let name = words::days_after(start, day).strftime("%a").to_string();
        div().flex_1().text_center().child(name.chars().take(2).collect::<String>())
    });
    let circle = (room / 7.).floor().min(pt(24.).into());
    // Always six weeks, so that nothing below it jumps.
    let weeks = (0..6).map(|week| {
        let days = (0..7).map(|day| {
            let day = words::days_after(start, week * 7 + day);
            small_day(page, day, circle, cx)
        });
        // The days that the page shows lie on one band, with round ends like everything that is selected.
        let days = days.collect::<Vec<_>>();
        let shown = |day: &i32| {
            let day = words::days_after(start, week * 7 + day);
            highlights && from <= day && day < to
        };
        let (before, inside) = ((0..7).take_while(|day| !shown(day)).count(), (0..7).filter(shown).count());
        let band = (inside > 0).then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(before as f32 / 7.))
                .w(relative(inside as f32 / 7.))
                .rounded_full()
                .bg(c.selected)
        });
        div().relative().flex().h(high(26.)).children(band).children(days)
    });
    let weeks: Vec<_> = weeks.collect();
    let month = page.small.strftime(if room < room_for_month() { "%b %Y" } else { "%B %Y" }).to_string();
    div()
        .flex()
        .flex_none()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .pl(px(8.))
                .pb(px(6.))
                .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(month))
                .child(back)
                .child(on),
        )
        .child(
            div().flex().pb(px(2.)).text_fine(&style).text_color(c.text_tertiary).children(names.collect::<Vec<_>>()),
        )
        .children(weeks)
        .into_any_element()
}

fn small_day(page: &CalendarPage, day: Date, circle: f32, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let (is_today, picked) = (day == page.today, day == page.day);
    let outside = day.month() != page.small.month();
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id(SharedString::from(format!("small-{day}")))
                .flex()
                .items_center()
                .justify_center()
                .size(px(circle))
                .rounded_full()
                .text_fine(&style)
                .text_color(match (is_today, outside) {
                    (true, _) => c.on_today,
                    (_, true) => c.text_disabled,
                    _ => c.text,
                })
                .border_1()
                .border_color(if picked && !is_today { c.accent } else { transparent_black() })
                .when(is_today, |this| this.bg(c.today).font_weight(FontWeight::SEMIBOLD))
                .when(!is_today, |this| this.hover(|this| this.bg(c.subtle_hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.go(day, cx)))
                .child(day.day().to_string()),
        )
        .into_any_element()
}

/// The mark before the name of a calendar, in its color. Of round ones only one can be on.
pub fn check(on: bool, is_round: bool, tint: Tint) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded(px(if is_round { 8. } else { 4. }))
        .border_2()
        .border_color(tint.plain)
        .bg(if on { tint.plain } else { transparent_black() })
        .when(on, |this| this.child(Icon::Check.size(px(12.)).text_color(tint.on_plain)))
}

fn row(page: &CalendarPage, calendar: &Calendar, cx: &mut Context<CalendarPage>) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let id = calendar.id;
    let tint = Tint::of(&calendar.details.color, &style);
    let combined = matches!(calendar.details.content, CalendarContent::Combined { .. });
    let is_theirs = matches!(calendar.details.content, CalendarContent::Shared { .. });
    let on = if combined { page.only == Some(id) } else { page.shown().contains(&id) };
    let group = SharedString::from(format!("calendar-{id}"));
    let mark = check(on, combined, tint);
    let (this, edited) = (cx.weak_entity(), calendar.clone());
    let deeds = Rc::new(move |index: usize, window: &mut Window, cx: &mut App| {
        let _ = this.update(cx, |this, cx| match index {
            0 => {
                this.only = if this.only == Some(id) { None } else { Some(id) };
                this.keep(cx);
                cx.notify();
            }
            1 => CalendarEditor::open(Some(edited.clone()), this.known(), window, cx),
            _ if is_theirs => hide_shared(vec![id], format!("“{}”", edited.details.name), cx),
            _ => share(ToShare::new(CALENDARS, id, edited.details.name.clone()), window, cx),
        });
    });
    let is_only = page.only == Some(id);
    let options = move || {
        let only = if is_only { "Show all calendars" } else { "Show only this calendar" };
        vec![
            Picked::from(only).icon(Icon::Eye),
            Picked::from("Edit calendar").icon(Icon::Edit),
            match is_theirs {
                true => Picked::from("Hide calendar").icon(Icon::Named("eye-off")).divided(),
                false => Picked::from("Share").icon(Icon::Named("share")),
            },
        ]
    };
    let seen = OtherHomes::who_see(CALENDARS, id, cx);
    let seen = (!seen.is_empty()).then(|| {
        let words = SharedString::from(format!("Shared with {}", seen.join(", ")));
        div()
            .id("seen")
            .flex_none()
            .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            .child(Icon::Named("homes").size(px(14.)).text_color(c.text_tertiary))
    });
    let icon = calendar.details.icon.as_ref();
    let icon = icon.map(|icon| Picture::new(icon).size(px(16.)).when(!on, |this| this.opacity(0.45)));
    let from_button = deeds.clone();
    // In the place of the icon while somebody points at the row, so that the name has all the room that is left.
    let more = Button::icon_only(SharedString::from(format!("edit-{id}")), Icon::More, "More").on_click(
        move |event, window, cx| {
            cx.stop_propagation();
            let deeds = from_button.clone();
            let run = move |index, window: &mut Window, cx: &mut App| deeds(index, window, cx);
            open_menu(event.position(), options(), run, window, cx);
        },
    );
    let more = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.)
        .group_hover(group.clone(), |this| this.opacity(1.))
        .child(more);
    div()
        .id(SharedString::from(format!("row-{id}")))
        .role(Role::CheckBox)
        .aria_label(calendar.details.name.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .group(group.clone())
        .flex()
        .items_center()
        .gap(px(10.))
        .h(high(28.))
        .pl(px(8.))
        .pr(px(2.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            if combined {
                this.only = if this.only == Some(id) { None } else { Some(id) };
            } else {
                this.tick_calendar(id, cx);
            }
            this.keep(cx);
            cx.notify();
        }))
        .right_click_menu(move |_, _| {
            let deeds = deeds.clone();
            (options(), move |index, window: &mut Window, cx: &mut App| deeds(index, window, cx))
        })
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .when(!on, |this| this.text_color(c.text_secondary))
                .child(calendar.details.name.clone()),
        )
        .children(seen)
        .children(page.problems.get(&id).filter(|_| on).cloned().map(|reason| {
            div()
                .id("problem")
                .flex_none()
                .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
                .child(Icon::Warning.size(px(14.)).text_color(c.waiting_text))
        }))
        .child(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.))
                .children(icon.map(|icon| div().group_hover(group.clone(), |this| this.opacity(0.)).child(icon)))
                .child(more),
        )
        .into_any_element()
}
