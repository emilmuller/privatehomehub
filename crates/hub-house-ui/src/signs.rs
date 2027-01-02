//! The icons of devices, and what they shine in.

use gpui_kit::prelude::*;
use gpui_kit::{Div, Hsla, Pixels, div, rgb};
use hub_client::protocol::house::{Device, DeviceKind};
use hub_colors::Hue;
use hub_ui::{Icon, Style, legible};
use hub_views::house;

pub fn icon(device: &Device) -> Icon {
    named(house::icon(device))
}

/// Anything nobody has drawn looks like something to read about.
pub fn named(name: &str) -> Icon {
    Icon::named(name).unwrap_or(Icon::Info)
}

/// Whether it is on without a reason to look there, such as a heater that has nothing to do.
pub fn rests(device: &Device) -> bool {
    device.is_on == Some(true) && device.kind == DeviceKind::Climate && !house::is_busy(device)
}

/// Its icon in a circle, which shines while it is on.
pub fn badge(device: &Device, size: Pixels, style: &Style) -> Div {
    let c = &style.colors;
    let tint = tint(device, style);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded_full()
        .map(|this| match device.is_on == Some(true) && device.reachable {
            true if rests(device) && style.dark => this.bg(tint.opacity(0.18)).text_color(tint),
            true if rests(device) => this.bg(tint.opacity(0.18)).text_color(legible(tint, gpui_kit::white(), 3.8)),
            true => this.bg(tint).text_color(ink_on(tint)),
            false => this.bg(c.subtle_hover).text_color(c.text_secondary),
        })
        .child(icon(device).size(size * 0.53).plain())
}

/// Dark on what shines, and light on what does not.
pub fn ink_on(color: Hsla) -> Hsla {
    let light = color.to_rgb();
    let light = 0.299 * light.r + 0.587 * light.g + 0.114 * light.b;
    if light > 0.55 { gpui_kit::black().opacity(0.78) } else { gpui_kit::white() }
}

/// The color of the light that a lamp gives. Warm white if it does not say.
pub fn glow(device: &Device) -> Hsla {
    let details = &device.details;
    let named = details.color.as_deref().and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok());
    if let Some(color) = named {
        let mut color: Hsla = rgb(color).into();
        // A lamp shines, however dark its color is.
        color.l = color.l.max(0.6);
        return color;
    }
    white_of(details.warmth.unwrap_or(2700.))
}

/// About what white looks like at this many kelvin, a little stronger than it really is.
pub fn white_of(kelvin: f64) -> Hsla {
    const KNOWN: [(f64, [f32; 3]); 5] = [
        (2000., [255., 157., 63.]),
        (2700., [255., 183., 98.]),
        (4000., [255., 219., 166.]),
        (5200., [250., 240., 228.]),
        (6500., [214., 230., 255.]),
    ];
    let kelvin = kelvin.clamp(KNOWN[0].0, KNOWN[KNOWN.len() - 1].0);
    let next = KNOWN.iter().position(|(at, _)| *at >= kelvin).unwrap_or(0).max(1);
    let ((from, a), (to, b)) = (KNOWN[next - 1], KNOWN[next]);
    let t = ((kelvin - from) / (to - from)) as f32;
    let [r, g, b] = [0, 1, 2].map(|part| (a[part] + (b[part] - a[part]) * t) / 255.);
    gpui_kit::Rgba { r, g, b, a: 1. }.into()
}

pub fn warm() -> Hsla {
    rgb(Hue::Orange.fill(false)).into()
}

pub fn cool() -> Hsla {
    rgb(Hue::Blue.fill(true)).into()
}

/// What something that is on shines in. Lamps and heaters have a color of their own, and all others that of the app.
pub fn tint(device: &Device, style: &Style) -> Hsla {
    let c = &style.colors;
    match (device.kind, device.state.as_deref()) {
        (DeviceKind::Light, _) => glow(device),
        (DeviceKind::Switch, _) if device.what.as_deref() == Some("heater") => warm(),
        (DeviceKind::Climate, Some("heating" | "preheating")) => warm(),
        (DeviceKind::Climate, Some("cooling")) => cool(),
        (DeviceKind::Climate, _) => match device.mode.as_deref() {
            Some("heat") => warm(),
            Some("cool") => cool(),
            _ => c.accent,
        },
        (DeviceKind::Alarm, Some("triggered")) => c.critical,
        // An open door is something to know about.
        (DeviceKind::Lock, _) => c.waiting,
        (DeviceKind::Cover, _) if device.is_careful("open") => c.waiting,
        _ => c.accent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_goes_from_warm_to_cold() {
        let (candle, day) = (white_of(1800.).to_rgb(), white_of(6500.).to_rgb());
        assert!(candle.r > candle.b + 0.5 && day.b > day.r);
    }
}
