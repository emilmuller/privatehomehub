//! Pictures to click for what an air conditioner does: its modes, how strongly it blows, and where to.

use std::{f32::consts::PI, rc::Rc};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Div, ElementId, FontWeight, Hsla, KeyDownEvent, LineCap, MouseButton, PathBuilder,
    PathStyle, Pixels, Point, Role, SharedString, Stateful, StrokeOptions, Toggled, Window, canvas, div, point, px,
    relative,
};
use hub_client::protocol::house::{Command, Device};
use hub_ui::{ActiveStyle, Icon, KeyboardFocus, StyledText};
use hub_views::house::{Air, Steps, mode_icon, plain, step_now};

use crate::{arrange::named, controls::Acts, signs};

/// How high the strongest step of a fan is, and the weakest as a part of that.
const BARS: f32 = 40.;
const LEAST: f32 = 0.3;
/// The picture of an airflow. The side of a unit on the wall with the blades below it, or the same from above.
const WIDE: f32 = 132.;
const HIGH: f32 = 104.;
const BLADE: [f32; 2] = [16., 74.];

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

fn sets(device: &Device, acts: &Acts) -> OnPick {
    let (of, acts) = (device.clone(), acts.clone());
    Rc::new(move |index, window, cx| {
        if let Some(mode) = of.details.modes.get(index) {
            acts(&of, Command::to("mode", mode.clone()), window, cx);
        }
    })
}

/// Which of its modes it is in, by its place.
fn now(device: &Device) -> Option<usize> {
    let mode = device.mode.as_ref()?;
    device.details.modes.iter().position(|known| known == mode)
}

/// One of a few things to choose, with the ground that it has while it is the chosen one.
fn option(
    id: impl Into<ElementId>,
    name: SharedString,
    is_on: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (id, style, radius) = (id.into(), cx.style(), px(10.));
    let c = &style.colors;
    let focus = KeyboardFocus::of(&id, window, cx);
    div()
        .id(id)
        .role(Role::RadioButton)
        .aria_label(name)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius)
        .text_caption(&style)
        .map(|this| match is_on {
            true => this.bg(c.accent_ground).text_color(c.on_accent).font_weight(FontWeight::MEDIUM),
            false => this.bg(c.control).text_color(c.text).hover(|this| this.bg(c.control_hover)),
        })
        .track_focus(&focus.handle)
        .children(focus.ring(radius, &style))
}

/// The modes of something that heats or cools, beside each other with their icons. Off isn't one of them if it has a switch.
/// None if one of them has no icon, or if there are too many.
pub fn modes(device: &Device, acts: &Acts, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    const MOST: usize = 6;
    let has_switch = device.can("on") && device.can("off");
    let all = device.details.modes.iter().enumerate();
    let all: Vec<(usize, &String)> = all.filter(|(_, mode)| !(has_switch && *mode == "off")).collect();
    if !device.can("mode") || !(2..=MOST).contains(&all.len()) {
        return None;
    }
    let all: Vec<_> =
        all.into_iter().map(|(index, mode)| Some((index, mode, mode_icon(mode)?))).collect::<Option<_>>()?;
    let (pick, now, style) = (sets(device, acts), now(device), cx.style());
    let mut buttons = Vec::new();
    for (index, mode, icon) in all {
        let (pick, is_on) = (pick.clone(), now == Some(index));
        let tint = signs::tint(&Device { mode: Some(mode.clone()), state: None, ..device.clone() }, &style);
        let name = SharedString::from(plain(mode));
        let button = option(named(&format!("mode {index}"), device.id), name.clone(), is_on, window, cx)
            .flex_1()
            .min_w_0()
            .flex_col()
            .gap(px(4.))
            .py(px(8.))
            .when(is_on, |this| this.bg(tint).text_color(signs::ink_on(tint)))
            .child(Icon::Named(icon).size(px(20.)).plain())
            .child(div().truncate().child(name))
            .on_click(move |_, window, cx| pick(index, window, cx));
        buttons.push(button);
    }
    let row = div().id("modes").role(Role::RadioGroup).aria_label("Mode").flex().gap(px(6.)).children(buttons);
    Some(row.into_any_element())
}

/// What one setting of an air conditioner looks like: its name, how it is, and the picture. None if nobody has drawn one for
/// it, such as for words that only its maker knows.
pub fn picture(device: &Device, name: String, acts: &Acts, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let air = Air::of(device).filter(|_| device.can("mode"))?;
    let steps = air.steps(device)?;
    let style = cx.style();
    let drawn = match air {
        Air::Speed => speed(device, &steps, acts, window, cx),
        Air::UpDown | Air::Sides => airflow(device, air, &steps, acts, window, cx),
    };
    // Beside another one, there is no room for both in a line.
    let head = match is_narrow(device) {
        true => div().flex().flex_col(),
        false => div().flex().items_baseline().justify_between().gap(px(8.)),
    };
    let head = head
        .child(div().min_w_0().truncate().text_body(&style).child(name))
        .child(div().flex_none().text_caption(&style).child(step_now(device, &steps)));
    let card = div()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(12.))
        .rounded(style.metrics.card_radius)
        .bg(style.colors.card);
    Some(card.child(head).child(drawn).into_any_element())
}

/// What is no step, such as `Auto` and `Swing`.
fn others(device: &Device, steps: &Steps, acts: &Acts, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let (pick, now) = (sets(device, acts), now(device));
    let one = |index: usize, window: &mut Window, cx: &mut App| {
        let pick = pick.clone();
        let name = SharedString::from(plain(&device.details.modes[index]));
        option(named(&format!("other {index}"), device.id), name.clone(), now == Some(index), window, cx)
            .h(px(28.))
            .px(px(10.))
            .child(name)
            .on_click(move |_, window, cx| pick(index, window, cx))
            .into_any_element()
    };
    steps.others.iter().map(|index| one(*index, window, cx)).collect()
}

/// Bars that get higher. While it chooses by itself, they show how strongly it blows in a lighter color.
fn speed(device: &Device, steps: &Steps, acts: &Acts, window: &mut Window, cx: &mut App) -> AnyElement {
    let (pick, style, now) = (sets(device, acts), cx.style(), now(device));
    let c = style.colors.clone();
    let chosen = now.and_then(|now| steps.steps.iter().position(|step| *step == now));
    let count = steps.steps.len();
    let itself = device.level.filter(|_| chosen.is_none()).map(|level| (level / 100. * count as f64).round() as usize);
    let (filled, color) = match chosen {
        Some(chosen) => (chosen + 1, c.accent),
        None => (itself.unwrap_or_default(), c.accent.opacity(0.45)),
    };
    let mut bars = Vec::new();
    for (place, index) in steps.steps.iter().copied().enumerate() {
        let pick = pick.clone();
        let share = LEAST + (1. - LEAST) * place as f32 / (count - 1).max(1) as f32;
        let name = SharedString::from(plain(&device.details.modes[index]));
        let (id, words) = (ElementId::from(named(&format!("speed {index}"), device.id)), name.clone());
        let (focus, group) = (KeyboardFocus::of(&id, window, cx), named(&format!("bar {index}"), device.id));
        let is_filled = place < filled;
        let bar = div()
            .w_full()
            .h(relative(share))
            .rounded(px(5.))
            .bg(if is_filled { color } else { c.subtle_pressed })
            .when(!is_filled, |this| this.group_hover(group.clone(), |this| this.bg(c.accent.opacity(0.3))));
        // The whole height can be clicked, because the first one is small.
        bars.push(
            div()
                .id(id)
                .group(group)
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_toggled(if chosen == Some(place) { Toggled::True } else { Toggled::False })
                .relative()
                .flex_1()
                .h_full()
                .flex()
                .items_end()
                .cursor_pointer()
                .track_focus(&focus.handle)
                .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
                .on_click(move |_, window, cx| pick(index, window, cx))
                .child(bar)
                .children(focus.ring(px(5.), &style)),
        );
    }
    let bars = div().flex_1().flex().gap(px(5.)).h(px(BARS)).children(bars);
    let others = others(device, steps, acts, window, cx);
    div().flex().items_center().gap(px(10.)).children(others).child(bars).into_any_element()
}

/// The way that the air goes at one of several steps, from where it comes out.
fn way(air: Air, place: usize, count: usize) -> Point<f32> {
    let share = place as f32 / (count - 1).max(1) as f32;
    match air {
        // From straight ahead to almost straight down.
        Air::UpDown | Air::Speed => {
            let (y, x) = ((4. + 80. * share) / 180. * PI).sin_cos();
            point(x, y)
        }
        // From one side to the other, as somebody in the room sees it.
        Air::Sides => {
            let (x, y) = ((-60. + 120. * share) / 180. * PI).sin_cos();
            point(x, y)
        }
    }
}

/// The unit in the picture, and where the air comes out of it.
fn unit(air: Air) -> (Bounds<Pixels>, Point<Pixels>) {
    let of = |x: f32, y: f32, width: f32, height: f32| Bounds {
        origin: point(px(x), px(y)),
        size: gpui_kit::size(px(width), px(height)),
    };
    match air {
        Air::Sides => (of(WIDE / 2. - 30., 4., 60., 14.), point(px(WIDE / 2.), px(14.))),
        _ => (of(4., 4., 30., 20.), point(px(30.), px(20.))),
    }
}

/// Which step somebody points at. None if that is on the unit or beside everything.
fn step_at(place: Point<Pixels>, air: Air, count: usize) -> Option<usize> {
    let away = place - unit(air).1;
    let (x, y) = (away.x.as_f32(), away.y.as_f32());
    if !(BLADE[0] * 0.6..BLADE[1] + 14.).contains(&x.hypot(y)) {
        return None;
    }
    let closeness = |step: usize| {
        let way = way(air, step, count);
        way.x * x + way.y * y
    };
    (0..count).max_by(|a, b| closeness(*a).total_cmp(&closeness(*b)))
}

fn blade(from: Point<Pixels>, way: Point<f32>, [near, far]: [f32; 2], width: f32, color: Hsla, window: &mut Window) {
    let stroke = StrokeOptions { line_width: width, line_cap: LineCap::Round, ..Default::default() };
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(stroke));
    let at = |far: f32| from + point(px(way.x * far), px(way.y * far));
    path.move_to(at(near));
    path.line_to(at(far));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The unit with a blade for every way in which the air can go.
fn airflow(device: &Device, air: Air, steps: &Steps, acts: &Acts, window: &mut Window, cx: &mut App) -> AnyElement {
    let (pick, style, now) = (sets(device, acts), cx.style(), now(device));
    let c = style.colors.clone();
    let chosen = now.and_then(|now| steps.steps.iter().position(|step| *step == now));
    let is_swinging = device.mode.as_deref().is_some_and(|mode| mode.eq_ignore_ascii_case("swing"));
    let id = ElementId::from(named("airflow", device.id));
    let pointed = window.use_keyed_state((id.clone(), "pointed"), cx, |_, _| None::<usize>);
    let place = window.use_keyed_state((id.clone(), "place"), cx, |_, _| Bounds::<Pixels>::default());
    let focus = KeyboardFocus::of(&id, window, cx);
    let count = steps.steps.len();
    let hovered = *pointed.read(cx);
    let measured = place.clone();
    let (ground, quiet, accent) = (c.text_tertiary.opacity(0.55), c.subtle_pressed, c.accent);
    let picture = canvas(
        move |bounds, _, cx| measured.update(cx, |place, _| *place = bounds),
        move |bounds, (), window, _| {
            let (unit, outlet) = unit(air);
            let from = bounds.origin + outlet;
            for step in 0..count {
                let (way, is_chosen) = (way(air, step, count), chosen == Some(step));
                let (color, width) = match (is_chosen, hovered == Some(step)) {
                    (true, _) => (accent, 8.),
                    (false, true) => (accent.opacity(0.4), 7.),
                    (false, false) if is_swinging => (accent.opacity(0.55), 6.),
                    _ => (quiet, 6.),
                };
                blade(from, way, BLADE, width, color, window);
            }
            let unit = Bounds { origin: bounds.origin + unit.origin, size: unit.size };
            window.paint_quad(gpui_kit::fill(unit, ground).corner_radii(px(5.)));
        },
    );
    let step_of = {
        let place = place.clone();
        move |at: Point<Pixels>, cx: &App| step_at(at - place.read(cx).origin, air, count)
    };
    let (pointed_at, left) = (step_of.clone(), pointed.clone());
    let point_at = move |at: Option<usize>, cx: &mut App| {
        if *pointed.read(cx) != at {
            pointed.update(cx, |pointed, cx| {
                *pointed = at;
                cx.notify();
            });
        }
    };
    let (by_click, by_key, all, order) = (pick.clone(), pick, steps.steps.clone(), steps.steps.clone());
    let words = SharedString::from(format!("{}. {}", device.name, step_now(device, steps)));
    let drawn = div()
        .id(id)
        .role(Role::Slider)
        .aria_label(words)
        .relative()
        .flex_none()
        .w(px(WIDE))
        .h(px(HIGH))
        .track_focus(&focus.handle)
        .when(hovered.is_some(), |this| this.cursor_pointer())
        .on_mouse_move(move |event, _, cx| point_at(pointed_at(event.position, cx), cx))
        .on_hover(move |is_here, _, cx| {
            if !is_here {
                left.update(cx, |pointed, cx| {
                    *pointed = None;
                    cx.notify();
                });
            }
        })
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            if let Some(step) = step_of(event.position, cx) {
                by_click(all[step], window, cx);
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let next = match event.keystroke.key.as_str() {
                "left" | "up" => chosen.map_or(0, |chosen| chosen.saturating_sub(1)),
                "right" | "down" => chosen.map_or(0, |chosen| (chosen + 1).min(count - 1)),
                _ => return,
            };
            cx.stop_propagation();
            by_key(order[next], window, cx);
        })
        .child(picture.size_full())
        .children(focus.ring(px(8.), &style));
    let others = others(device, steps, acts, window, cx);
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .child(drawn)
        .child(div().flex().flex_wrap().justify_center().gap(px(6.)).children(others))
        .into_any_element()
}

/// Whether there is a picture for a setting, and whether two of them fit beside each other.
pub fn is_narrow(device: &Device) -> bool {
    matches!(Air::of(device), Some(Air::UpDown | Air::Sides))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_finds_the_blade_it_is_on() {
        for air in [Air::UpDown, Air::Sides] {
            let outlet = unit(air).1;
            for step in 0..5 {
                let way = way(air, step, 5);
                let at = outlet + point(px(way.x * 50.), px(way.y * 50.));
                assert_eq!(step_at(at, air, 5), Some(step));
                assert!((0. ..WIDE).contains(&(outlet.x.as_f32() + way.x * BLADE[1])), "{air:?} {step}");
                assert!((0. ..HIGH).contains(&(outlet.y.as_f32() + way.y * BLADE[1])), "{air:?} {step}");
            }
            assert_eq!(step_at(outlet, air, 5), None, "that is on the unit");
        }
    }

    #[test]
    fn left_is_left() {
        assert!(way(Air::Sides, 0, 5).x < -0.8 && way(Air::Sides, 4, 5).x > 0.8);
        assert!(way(Air::UpDown, 0, 5).y < 0.1 && way(Air::UpDown, 4, 5).y > 0.9);
    }
}
