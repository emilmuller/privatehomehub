//! The picture on top of the page: the hub in the middle of the apps that use it.
//!
//! It stands still, and moves when something happens. A light runs from the hub to an app when the page opens, and again
//! each time that app has used the hub.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, BoxShadow, Hsla, PathBuilder, Pixels, Point, SharedString, canvas, div, ease_in_out,
    point, px,
};
use hub_client::protocol::apps::ConnectedApp;
use hub_ui::{ActiveStyle, logo};

use crate::look::tile;

pub const WIDTH: f32 = 460.;
pub const HEIGHT: f32 = 230.;
const HUB: f32 = 68.;

/// Where apps stand, seen from the hub, and how large they are. A few apps look balanced too, so the order matters.
const SPOTS: [(f32, f32, f32); 6] =
    [(126., -56., 46.), (-122., 50., 46.), (128., 58., 40.), (-116., -62., 40.), (198., -2., 34.), (-194., -8., 34.)];

/// What stands there before there are any apps.
const EXAMPLES: [&str; 4] = ["Thunderbird", "Claude", "Outlook", "Apple Calendar"];

struct Star {
    name: String,
    /// Changes when the app has used the hub.
    pulse: SharedString,
}

/// `None` while nobody knows yet which apps there are.
pub fn constellation(apps: Option<&[ConnectedApp]>, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let (thread_color, lamp) = (style.colors.accent_text, style.colors.accent);
    let real = apps.is_some_and(|apps| !apps.is_empty());
    let stars: Vec<Star> = match apps {
        Some([]) => EXAMPLES.map(|name| Star { name: name.into(), pulse: name.into() }).into(),
        known => by_age(known.unwrap_or_default())
            .into_iter()
            .map(|app| Star {
                name: app.name.clone(),
                pulse: format!("{}-{}", app.id, app.last_used_at.map_or(0, |moment| moment.as_second())).into(),
            })
            .collect(),
    };
    // The last place says how many more there are, if there are more than places.
    let more = stars.len().checked_sub(SPOTS.len() - 1).filter(|more| *more > 1);
    let shown = if more.is_some() { SPOTS.len() - 1 } else { stars.len() };
    let places = SPOTS.iter().copied().take(shown + usize::from(more.is_some()));

    let threads: Vec<_> = places.clone().map(|(x, y, size)| Thread::to(x, y, size)).collect();
    div()
        .relative()
        .flex_none()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .child(ring(74., thread_color))
        .child(ring(112., thread_color))
        .child(lines(threads.clone(), thread_color.opacity(if real { 0.6 } else { 0.28 })))
        .children(stars.iter().zip(threads).take(if real { shown } else { 0 }).enumerate().map(
            |(index, (star, thread))| light(star.pulse.clone(), thread, lamp, Duration::from_millis(90 * index as u64)),
        ))
        .children(stars.iter().zip(places).take(shown).map(|(star, (x, y, size))| {
            at(x, y, size)
                .rounded(px(size * 0.26))
                .when(real, |this| this.shadow(vec![glow(style.colors.card_shadow, 18., 6.)]))
                .when(!real, |this| this.opacity(0.5))
                .child(tile(&star.name, px(size), cx))
        }))
        .children(more.map(|more| {
            let (x, y, size) = SPOTS[SPOTS.len() - 1];
            at(x, y, size)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(size * 0.26))
                .bg(style.colors.glow)
                .text_color(style.colors.accent_text)
                .text_size(px(13.))
                .child(format!("+{more}"))
        }))
        .child(
            at(0., 0., HUB)
                .rounded(px(HUB * 0.24))
                .shadow(vec![glow(lamp.opacity(0.6), 60., 0.), glow(style.colors.card_shadow, 16., 6.)])
                .child(logo(px(HUB))),
        )
}

/// The list has what was used last on top. Here every app keeps its place.
fn by_age(apps: &[ConnectedApp]) -> Vec<&ConnectedApp> {
    let mut apps: Vec<_> = apps.iter().collect();
    apps.sort_by_key(|app| (app.connected_at, app.id));
    apps
}

/// The way from the hub to an app, slightly bent.
#[derive(Clone, Copy)]
struct Thread {
    from: (f32, f32),
    bend: (f32, f32),
    to: (f32, f32),
}

impl Thread {
    /// It ends where the tile of the app begins, because examples are see-through.
    fn to(x: f32, y: f32, size: f32) -> Self {
        let reach = 1. - size * 0.52 / x.hypot(y);
        let (x, y) = (x * reach, y * reach);
        let (cx, cy) = (WIDTH / 2., HEIGHT / 2.);
        Self { from: (cx, cy), bend: (cx + x * 0.5 - y * 0.16, cy + y * 0.5 + x * 0.16), to: (cx + x, cy + y) }
    }

    /// Where something is that has gone this part of the way, from 0 to 1.
    fn along(&self, t: f32) -> (f32, f32) {
        let mix = |a: f32, b: f32, c: f32| (1. - t) * (1. - t) * a + 2. * t * (1. - t) * b + t * t * c;
        (mix(self.from.0, self.bend.0, self.to.0), mix(self.from.1, self.bend.1, self.to.1))
    }
}

fn lines(threads: Vec<Thread>, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let place = |(x, y): (f32, f32)| -> Point<Pixels> { bounds.origin + point(px(x), px(y)) };
            for thread in threads {
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(place(thread.from));
                path.curve_to(place(thread.to), place(thread.bend));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// A light that runs along a thread once, for each new `pulse`.
fn light(pulse: SharedString, thread: Thread, lamp: Hsla, after: Duration) -> impl IntoElement {
    const RUN: Duration = Duration::from_millis(850);
    const SIZE: f32 = 6.;
    let whole = RUN + after;
    let wait = after.as_secs_f32() / whole.as_secs_f32();
    div().absolute().size(px(SIZE)).rounded_full().bg(lamp).shadow(vec![glow(lamp, 14., 0.)]).with_animation(
        pulse,
        Animation::new(whole),
        move |dot, t| {
            let t = ((t - wait) / (1. - wait)).clamp(0., 1.);
            let (x, y) = thread.along(ease_in_out(t));
            // It comes out from behind the hub and is gone when it reaches the app.
            dot.left(px(x - SIZE / 2.)).top(px(y - SIZE / 2.)).opacity(if t <= 0. || t >= 1. { 0. } else { 1. })
        },
    )
}

/// A square around a spot, seen from the hub.
fn at(x: f32, y: f32, size: f32) -> gpui_kit::Div {
    div().absolute().left(px(WIDTH / 2. + x - size / 2.)).top(px(HEIGHT / 2. + y - size / 2.)).size(px(size))
}

fn ring(radius: f32, color: Hsla) -> impl IntoElement {
    at(0., 0., radius * 2.).rounded_full().border_1().border_color(color.opacity(0.12))
}

fn glow(color: Hsla, blur: f32, down: f32) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(down)), blur_radius: px(blur), spread_radius: px(0.), inset: false }
}
