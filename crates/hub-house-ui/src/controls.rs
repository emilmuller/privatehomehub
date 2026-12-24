//! Everything that one device can do, in a small window beside the page. What it shows depends only on what the device
//! says it understands, so it fits devices that nobody has thought of yet.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, Hsla, MouseDownEvent, Role, SharedString, Window, div, hsla, px, rgb,
};
use hub_app::words::ago;
use hub_client::protocol::house::{Command, Device, DeviceKind};
use hub_ui::{
    ActiveStyle, Button, Choice, Icon, Kind, Notice, Picked, Segmented, Slider, StyledText, Tone, open_beside, smooth,
    switch,
};
use uuid::Uuid;

use crate::{
    dial::Dial,
    state::{House, act},
    tile::{menu, step},
    words,
};

/// Colors that lamps look good in.
const COLORS: [u32; 8] = [0xff5a4d, 0xff9a3d, 0xffd84d, 0x6fdc6b, 0x45d4d0, 0x4c9dff, 0x9a6bff, 0xff6fb5];
/// More of them than this need a list.
const SIDE_BY_SIDE: usize = 4;

pub fn open(device: &Device, window: &mut Window, cx: &mut App) {
    let id = device.id;
    open_beside(device.name.clone(), px(340.), move |_, cx| cx.new(|cx| Controls::new(id, cx)), window, cx);
}

struct Controls {
    id: Uuid,
    house: Entity<House>,
}

impl Controls {
    fn new(id: Uuid, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        Self { id, house }
    }
}

/// `#rrggbb`, the way plugins want it.
fn code(color: Hsla) -> String {
    let color = color.to_rgb();
    let [r, g, b] = [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn sends(device: &Device, command: impl Fn(f32) -> Command + 'static) -> impl Fn(f32, &mut Window, &mut App) + 'static {
    let device = device.clone();
    move |share, window, cx| act(&device, command(share), window, cx)
}

fn button(device: &Device, name: &'static str, label: &'static str, icon: &'static str) -> Option<Button> {
    let of = device.clone();
    let press = move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
        act(&of, Command::new(name), window, cx);
    };
    device.can(name).then(|| Button::new(name, label).icon(Icon::Named(icon)).on_click(press))
}

/// How bright, how warm and which color.
fn light(device: &Device, cx: &App) -> Vec<AnyElement> {
    let details = &device.details;
    let mut parts = Vec::new();
    let (warmest, coolest) = (details.warmest.unwrap_or(2000.), details.coolest.unwrap_or(6500.));
    if device.can("warmth") && coolest > warmest {
        let share = details.warmth.map_or(0.3, |warmth| (warmth - warmest) / (coolest - warmest)) as f32;
        let colors =
            (0..=4).map(|part| words::white_of(warmest + (coolest - warmest) * f64::from(part) / 4.)).collect();
        // Nobody sees a difference of less than fifty.
        let to = move |share: f32| {
            let kelvin = warmest + (coolest - warmest) * f64::from(share);
            Command::to("warmth", ((kelvin / 50.).round() * 50.).clamp(warmest, coolest))
        };
        let warmth = Slider::new("warmth", "Color temperature", share, sends(device, to)).between(colors);
        let warmth = match details.warmth {
            Some(kelvin) => warmth.words(format!("{} K", hub_app::words::count(kelvin.round() as u64))),
            None => warmth,
        };
        parts.push(warmth.into_any_element());
    }
    if device.can("color") {
        let ring = cx.style().colors.text;
        let hue = details.color.as_ref().map(|_| words::glow(device).h);
        let rainbow = (0..=12).map(|part| hsla(part as f32 / 12., 0.9, 0.62, 1.)).collect();
        let to = |share: f32| Command::to("color", code(hsla(share.min(0.999), 1., 0.6, 1.)));
        parts.push(
            Slider::new("color", "Color", hue.unwrap_or(0.), sends(device, to)).between(rainbow).into_any_element(),
        );
        let now = details.color.clone();
        let dots = COLORS.map(|color| {
            let (of, name) = (device.clone(), format!("#{color:06x}"));
            let is_now = now.as_ref().is_some_and(|now| now.eq_ignore_ascii_case(&name));
            div()
                .id(SharedString::from(name.clone()))
                .role(Role::Button)
                .aria_label(name.clone())
                .flex_none()
                .size(px(28.))
                .rounded_full()
                .border_2()
                .border_color(if is_now { ring } else { gpui_kit::transparent_black() })
                .p(px(2.))
                .cursor_pointer()
                .hover(|this| this.opacity(0.8))
                .on_click(move |_, window, cx| act(&of, Command::to("color", name.clone()), window, cx))
                .child(div().size_full().rounded_full().bg(rgb(color)))
        });
        parts.push(div().flex().justify_between().children(dots).into_any_element());
    }
    parts
}

/// What it should reach: a dial for how warm it is, and a line with steps for any other number.
fn target(device: &Device, cx: &App) -> Option<AnyElement> {
    let target = device.target.filter(|_| device.can("target"))?;
    let unit = device.unit.as_deref();
    let style = cx.style();
    let details = &device.details;
    let limits = details.least.zip(details.most).filter(|(least, most)| most > least);
    let stepper = |name: &'static str, icon: &'static str, words: &'static str, turns: f64| {
        let of = device.clone();
        Button::icon_only(name, Icon::Named(icon), words)
            .large()
            .on_click(move |_, window, cx| act(&of, step(&of, turns), window, cx))
    };
    let (less, more) = (stepper("less", "minus", "Decrease", -1.), stepper("more", "add", "Increase", 1.));
    let big = words::measure(target, unit);
    // The nearest step to wherever somebody points.
    let nearest = {
        let of = device.clone();
        move |value: f64| step(&Device { target: Some(value), ..of.clone() }, 0.)
    };
    if let (DeviceKind::Climate, Some((least, most))) = (device.kind, limits) {
        let of = device.clone();
        let dial = Dial {
            id: "dial".into(),
            least,
            most,
            target,
            value: device.value,
            color: if device.is_on == Some(false) { style.colors.text_tertiary } else { words::tint(device, &style) },
            big: big.into(),
            small: device.value.map(|value| format!("{} now", words::measure(value, unit))).unwrap_or_default().into(),
            on_turn: std::rc::Rc::new(move |value, window, cx| {
                let command = nearest(value);
                if command.to.as_f64() != of.target {
                    act(&of, command, window, cx);
                }
            }),
        };
        let steps = div().flex().gap(px(16.)).mt(px(-34.)).child(less).child(more);
        return Some(div().flex().flex_col().items_center().child(dial).child(steps).into_any_element());
    }
    let line = limits.map(|(least, most)| {
        let share = ((target - least) / (most - least)) as f32;
        let to = move |share: f32| nearest(least + (most - least) * f64::from(share));
        Slider::new("target", "Set to", share, sends(device, to)).words(big.clone())
    });
    let number = line.is_none().then(|| div().text_title(&style).child(big));
    let row = div().flex().items_end().gap(px(10.)).child(less);
    let middle = div().flex_1().min_w_0().children(line).children(number);
    Some(row.child(middle).child(more).into_any_element())
}

fn modes(device: &Device) -> Option<AnyElement> {
    let modes = &device.details.modes;
    if modes.is_empty() || !device.can("mode") {
        return None;
    }
    let names: Vec<SharedString> = modes.iter().map(|mode| words::plain(mode).into()).collect();
    let now = device.mode.as_ref().and_then(|now| modes.iter().position(|mode| mode == now));
    let of = device.clone();
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(mode) = of.details.modes.get(index) {
            act(&of, Command::to("mode", mode.clone()), window, cx);
        }
    };
    let letters: usize = names.iter().map(|name| name.len()).sum();
    if let (Some(now), true) = (now, names.len() <= SIDE_BY_SIDE && letters <= 24) {
        return Some(div().flex().justify_center().child(Segmented::of("mode", names, now, pick)).into_any_element());
    }
    let options = names.into_iter().map(Picked::from).collect();
    let label = match device.kind {
        DeviceKind::Media => "Source",
        DeviceKind::Setting => "Option",
        _ => "Mode",
    };
    let choice = Choice::new("mode", options, now).label(label).placeholder("Choose").width(px(296.)).on_pick(pick);
    Some(choice.into_any_element())
}

/// Buttons for everything that is neither on nor off.
fn deeds(device: &Device) -> Vec<Button> {
    let is_playing = device.state.as_deref() == Some("playing");
    let known = [
        button(device, "open", "Open", if device.kind == DeviceKind::Lock { "door" } else { "up" }),
        button(device, "stop", "Stop", "stop"),
        button(device, "close", "Close", "down"),
        button(device, "previous", "Previous", "skip-back"),
        button(device, "play", "Play", "play").filter(|_| !is_playing),
        button(device, "pause", "Pause", "pause").filter(|_| is_playing || device.kind != DeviceKind::Media),
        button(device, "next", "Next", "skip-next"),
        button(device, "start", "Start", "play"),
        button(device, "dock", "Return to dock", "home"),
        button(device, "lock", "Lock", "lock").filter(|_| device.is_on != Some(false)),
        button(device, "unlock", "Unlock", "unlock").filter(|_| device.is_on != Some(true)),
        button(device, "disarm", "Disarm", "unlock").filter(|_| device.is_on != Some(false)),
        button(device, "run", "Run", "play"),
    ];
    known.into_iter().flatten().collect()
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let Some(device) = self.house.read(cx).device(self.id) else {
            let words =
                if self.house.read(cx).loaded().ready().is_some() { "This device no longer exists" } else { "" };
            return div().text_body(&style).text_color(c.text_secondary).child(words);
        };
        let is_on = device.is_on == Some(true);
        let color = words::tint(&device, &style);
        let sign = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(44.))
            .rounded_full()
            .map(|this| match is_on {
                true => this.bg(color).text_color(crate::tile::ink_on(color)),
                false => this.bg(c.subtle_hover).text_color(c.text_secondary),
            })
            .child(words::icon(&device).size(px(24.)).plain());
        let switches = device.can("on") && device.can("off");
        let of = device.clone();
        let power = switches.then(|| {
            switch("power", "", is_on, cx, move |on, window, cx| {
                act(&of, Command::new(if on { "on" } else { "off" }), window, cx);
            })
        });
        // The dial says how warm it is.
        let has_dial = device.kind == DeviceKind::Climate && device.can("target") && device.reachable;
        let how = match device.state.as_deref().filter(|_| has_dial) {
            Some(state) => words::plain(state),
            None => words::how(&device),
        };
        let place = device.room.clone().unwrap_or_else(|| "No room".into());
        let heading = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(sign)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_strong(&style).child(if how.is_empty() { place.clone() } else { how }))
                    .child(div().truncate().text_caption(&style).child(place)),
            )
            .children(power);
        let level = device.can("level").then(|| {
            let share = device.level.filter(|_| is_on || device.kind == DeviceKind::Media).unwrap_or(0.);
            let to = |share: f32| Command::to("level", f64::from((share * 100.).round()));
            let line = Slider::new("level", words::level(device.kind), share as f32 / 100., sends(&device, to));
            let line = line.words(format!("{}%", share.round()));
            if device.kind == DeviceKind::Light { line.color(color) } else { line }
        });
        // Somebody has to say yes to every step then, which is no way to drag.
        let level = level.filter(|_| !device.needs_care("level"));
        let lamp = if device.kind == DeviceKind::Light { light(&device, cx) } else { Vec::new() };
        let deeds = deeds(&device);
        let deeds = (!deeds.is_empty()).then(|| div().flex().flex_wrap().justify_center().gap(px(8.)).children(deeds));
        let trouble = self.house.read(cx).trouble(self.id);
        let of = device.clone();
        let more = Button::icon_only("more", Icon::More, "More options").kind(Kind::Subtle);
        let more = div()
            .id("more-of-it")
            .capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| menu(&of, event.position, window, cx))
            .child(more);
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(heading)
            .child(
                smooth("trouble")
                    .in_gap(px(18.))
                    .children(trouble.map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words))),
            )
            .children(level)
            .children(lamp)
            .children(target(&device, cx))
            .children(modes(&device))
            .children(deeds)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_caption(&style).child(format!("Last changed {}", ago(device.changed_at))))
                    .child(more),
            )
    }
}
