//! The light behind the top of the calendar. Every month has its own, and it follows the seasons of the home.

use std::{fmt::Write, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, Context, ObjectFit, RenderImage, Window, div, ease_out_quint, img, px};
use hub_ui::{Climate, Land, Season};

pub const HEIGHT: f32 = 260.;
const WIDTH: f32 = 1400.;

/// What it depends on.
#[derive(Clone, Copy, PartialEq)]
pub struct Mood {
    pub month: i8,
    /// South of the equator, where July is in the middle of winter.
    pub south: bool,
    pub climate: Climate,
    pub dark: bool,
}

#[derive(Default)]
pub struct Backdrop {
    mood: Option<Mood>,
    picture: Option<Arc<RenderImage>>,
    before: Option<Arc<RenderImage>>,
    changes: usize,
}

impl Backdrop {
    pub fn set(&mut self, mood: Mood, cx: &mut Context<Self>) {
        if self.mood == Some(mood) {
            return;
        }
        self.mood = Some(mood);
        let renderer = cx.svg_renderer();
        let painted =
            cx.background_executor().spawn(async move { renderer.render_single_frame(paint(mood).as_bytes(), 1.) });
        cx.spawn(async move |this, cx| {
            let Ok(picture) = painted.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.mood != Some(mood) {
                    return;
                }
                let old = std::mem::replace(&mut this.before, this.picture.replace(picture));
                if let Some(old) = old {
                    cx.drop_image(old, None);
                }
                this.changes += 1;
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Backdrop {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let layer = |picture: &Arc<RenderImage>| {
            img(picture.clone()).object_fit(ObjectFit::Cover).absolute().top_0().right_0().w(px(WIDTH)).h(px(HEIGHT))
        };
        let quick = Animation::new(Duration::from_millis(420)).with_easing(ease_out_quint());
        div()
            .size_full()
            .overflow_hidden()
            .children(self.before.as_ref().map(|picture| {
                layer(picture).with_animation(("leave", self.changes), quick.clone(), |this, t| this.opacity(1. - t))
            }))
            .children(self.picture.as_ref().map(|picture| {
                layer(picture).with_animation(("arrive", self.changes), quick, |this, t| this.opacity(t))
            }))
    }
}

/// Three lights for each month, as north of the equator.
const MONTHS: [[&str; 3]; 12] = [
    ["#7fb0ff", "#b3a4ff", "#8fe3f5"],
    ["#a59dff", "#ff9bc8", "#97c8ff"],
    ["#8fdfaa", "#ffdc7d", "#9ad4ff"],
    ["#ffa9cc", "#a9e8a4", "#ffe08c"],
    ["#84dfa0", "#ffc3df", "#86d4ff"],
    ["#74d6ff", "#ffde6b", "#94ecb8"],
    ["#ffcc58", "#66d0ff", "#ff9f70"],
    ["#ffb05f", "#ffda6c", "#74d0e4"],
    ["#ffa96d", "#f5d164", "#bfa8ff"],
    ["#ff9050", "#ff7676", "#f0ba42"],
    ["#b79bff", "#ffa87a", "#8fb0d8"],
    ["#6f9cff", "#c09bff", "#ffab8f"],
];
/// Where it is warm all year.
const WARM: [[&str; 3]; 2] = [["#5fd6c4", "#ffd06a", "#ff9b85"], ["#ffb765", "#ff8f9c", "#7cc7ff"]];

fn paint(mood: Mood) -> String {
    let lights = if matches!(mood.climate.land, Land::Palms | Land::Desert) {
        WARM[usize::from(mood.climate.land == Land::Desert)]
    } else {
        let month = if mood.south { mood.month + 5 } else { mood.month - 1 };
        MONTHS[month as usize % 12]
    };
    let strength = if mood.dark { 0.34 } else { 0.62 };
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}" viewBox="0 0 {WIDTH} {HEIGHT}"><defs>"##
    );
    for (index, light) in lights.iter().enumerate() {
        let _ = write!(
            svg,
            r##"<radialGradient id="l{index}"><stop offset="0" stop-color="{light}" stop-opacity="{strength}"/><stop offset=".55" stop-color="{light}" stop-opacity="{:.3}"/><stop offset="1" stop-color="{light}" stop-opacity="0"/></radialGradient>"##,
            strength * 0.33
        );
    }
    svg.push_str(
        r##"<linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff"/><stop offset=".35" stop-color="#fff" stop-opacity=".8"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient><mask id="m"><rect width="100%" height="100%" fill="url(#f)"/></mask></defs><g mask="url(#m)">"##,
    );
    for (index, (x, y, rx, ry)) in
        [(1130., -20., 420., 230.), (760., 10., 460., 190.), (520., -40., 420., 220.)].into_iter().enumerate()
    {
        let _ = write!(svg, r##"<ellipse cx="{x}" cy="{y}" rx="{rx}" ry="{ry}" fill="url(#l{index})"/>"##);
    }
    svg.push_str(&drifting(mood));
    svg.push_str("</g></svg>");
    svg
}

/// What is in the air: snow, petals, leaves or specks of light.
fn drifting(mood: Mood) -> String {
    let climate = mood.climate;
    let warm = matches!(climate.land, Land::Palms | Land::Desert);
    let mut svg = String::new();
    for index in 0..20 {
        let spread = |by: f32| (index as f32 * by + 0.21).fract();
        let (x, y) = (850. + spread(0.618_034) * 540., 4. + spread(0.754_877) * 170.);
        let (size, turn) = (0.55 + spread(0.569_84) * 0.75, spread(0.33) * 360.);
        let clear = (0.35 + spread(0.41) * 0.45) * if mood.dark { 0.55 } else { 1. };
        let (shape, clear) = match climate.season {
            _ if warm => (speck(mood.dark), clear * 0.7),
            Season::Winter => (snow(mood.dark), clear),
            Season::Spring => (petal(mood.dark), clear),
            Season::Summer => (speck(mood.dark), clear * 0.8),
            Season::Autumn => (leaf(index), clear * 0.8),
        };
        let _ = write!(
            svg,
            r##"<g transform="translate({x:.1} {y:.1}) rotate({turn:.0}) scale({size:.2})" opacity="{clear:.2}">{shape}</g>"##
        );
    }
    svg
}

fn snow(dark: bool) -> String {
    let color = if dark { "#dbe6ff" } else { "#ffffff" };
    let mut arms = String::new();
    for arm in 0..6 {
        let _ = write!(
            arms,
            r##"<path transform="rotate({})" d="M0 0 V-9 M0 -5.500 l-2.600 -2.400 M0 -5.500 l2.600 -2.400"/>"##,
            arm * 60
        );
    }
    format!(r##"<g stroke="{color}" stroke-width="1.300" stroke-linecap="round" fill="none">{arms}</g>"##)
}

fn petal(dark: bool) -> String {
    let color = if dark { "#ffb7d3" } else { "#ff8fbb" };
    format!(r##"<path d="M0 -7 C5 -6 6 2 0 7 C-6 2 -5 -6 0 -7Z" fill="{color}" opacity=".7"/>"##)
}

fn speck(dark: bool) -> String {
    let color = if dark { "#ffe9a8" } else { "#ffffff" };
    format!(r##"<circle r="5" fill="{color}" opacity=".35"/><circle r="2.200" fill="{color}"/>"##)
}

fn leaf(index: usize) -> String {
    let color = ["#e8743b", "#d9483b", "#e9a52f", "#b9652c"][index % 4];
    format!(
        r##"<path d="M0 -9 C7 -5 7 4 0 9 C-7 4 -7 -5 0 -9Z" fill="{color}" opacity=".75"/><path d="M0 -6 V12" stroke="{color}" stroke-width="1.100" stroke-linecap="round"/>"##
    )
}
