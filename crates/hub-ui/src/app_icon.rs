//! Icons of apps, as macOS has them: a tile in a color of its own, with layers of glass on it.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{
    App, BoxShadow, Global, Hsla, IntoElement, Pixels, RenderImage, RenderOnce, Rgba, SvgRenderer, Window, black, div,
    img, prelude::*, px,
};
use hub_icons::Look;
use serde::{Deserialize, Serialize};

use crate::{Icon, style::own};

/// How the icons of all parts of the app look, also on the taskbar and in the Start menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconStyle {
    #[default]
    Default,
    Dark,
    Clear,
    /// All in the accent color.
    Tinted,
}

impl Global for IconStyle {}

impl IconStyle {
    pub(crate) fn look(self, accent: Hsla) -> Look {
        match self {
            Self::Default => Look::Default,
            Self::Dark => Look::Dark,
            Self::Clear => Look::Clear,
            Self::Tinted => {
                let Rgba { r, g, b, .. } = accent.into();
                Look::Tinted([r, g, b].map(|part| (part * 255.).round() as u8))
            }
        }
    }
}

/// Stands for a part of the app: where one goes there, and in the title of its window.
#[derive(IntoElement)]
pub struct AppIcon {
    icon: Icon,
    size: Pixels,
    style: Option<IconStyle>,
}

impl AppIcon {
    /// How round its corners are, compared with how large it is. For what lies on it. Its own corners begin more softly.
    pub const ROUND: f32 = 0.24;

    pub fn new(icon: Icon, size: Pixels) -> Self {
        Self { icon, size, style: None }
    }

    /// In another style than the one that people have chosen.
    pub fn in_style(mut self, style: IconStyle) -> Self {
        self.style = Some(style);
        self
    }
}

/// From this size on it has a shadow. Smaller ones stand in a line with words, and a shadow would only make them dirty.
const STANDS_OUT: Pixels = px(28.);

impl RenderOnce for AppIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { icon, size, style } = self;
        let scale = window.scale_factor();
        let pixels = (f32::from(size) * scale).round() as u32;
        // Also on a photo, where everything else is white, an icon has its colors.
        let own = own(cx);
        let look = style.map_or(own.app_icons, |style| style.look(own.colors.accent));
        let place = div().relative().flex_none().size(size).rounded(size * Self::ROUND);
        if pixels == 0 {
            return place;
        }
        let place = place.when(size >= STANDS_OUT && look != Look::Clear, |this| {
            let shadow = |down: f32, soft: f32, dark: f32| {
                BoxShadow::new(px(0.), size * down, black().opacity(dark)).blur_radius(size * soft)
            };
            this.shadow(vec![shadow(0.02, 0.06, 0.16), shadow(0.005, 0.015, 0.1)])
        });
        // Exactly as many pixels as it was drawn for, even where the size would end between two.
        let exact = px(pixels as f32 / scale);
        place.children(painted(icon.name(), pixels, look, cx).map(|image| img(image).size(exact)))
    }
}

/// What was painted already. It stays, because an app only shows so many icons in so many sizes.
#[derive(Default)]
struct Painted(HashMap<(&'static str, u32, Look), Arc<RenderImage>>);

impl Global for Painted {}

/// It is painted at once, so that it never appears later than what is around it. A large one takes a few milliseconds.
fn painted(name: &'static str, pixels: u32, look: Look, cx: &mut App) -> Option<Arc<RenderImage>> {
    let key = (name, pixels, look);
    if let Some(image) = cx.default_global::<Painted>().0.get(&key) {
        return Some(image.clone());
    }
    let image = exact(&hub_icons::app_svg(name, pixels, look, 0.)?, &cx.svg_renderer())?;
    cx.default_global::<Painted>().0.insert(key, image.clone());
    Some(image)
}

/// Paints a drawing with as many pixels as it was made for. gpui would paint twice as many, which takes four times as long,
/// and looks the same for shapes that end where a pixel does.
pub(crate) fn exact(svg: &str, painter: &SvgRenderer) -> Option<Arc<RenderImage>> {
    let image = painter.render_single_frame(svg.as_bytes(), 1. / gpui_kit::SMOOTH_SVG_SCALE_FACTOR);
    image.inspect_err(|error| tracing::error!(%error, "an icon cannot be painted")).ok()
}
