use std::{
    sync::Arc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, Div, FontWeight, Hsla, ObjectFit, PathBuilder, Pixels, RenderImage, SharedString,
    black, canvas, div, img, point, px,
};
use hub_map::{Spot, World};
use hub_tasks::Instant;
use hub_ui::{ActiveStyle, Avatar, Icon, OnGlass, Picture, StyledText, glass};
use uuid::Uuid;

/// Somebody or something on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub id: Uuid,
    pub spot: Spot,
    /// In metres. Shown when it is large enough to see.
    pub accuracy: Option<f64>,
    /// Where they are going, in degrees from north over east.
    pub heading: Option<f64>,
    pub looks: Looks,
    /// It has not been heard of for a while.
    pub is_old: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Looks {
    /// `person` is whose picture it shows, if they have one.
    Person {
        person: Option<Uuid>,
        name: SharedString,
        words: SharedString,
    },
    Home,
    /// Somewhere to go, as an icon on a disc of this color.
    Place {
        icon: Symbol,
        color: Hsla,
        name: SharedString,
        has_name: bool,
        /// The one that everything is about at the moment. It is a pin that points at it.
        is_chosen: bool,
    },
    /// Photos that were taken there. `None` until the picture is there.
    Photos {
        picture: Option<Arc<RenderImage>>,
        count: u32,
    },
}

/// What people know a place by.
#[derive(Debug, Clone, PartialEq)]
pub enum Symbol {
    Icon(Icon),
    /// One that people chose from all emoji.
    Emoji(SharedString),
}

impl From<Icon> for Symbol {
    fn from(icon: Icon) -> Self {
        Self::Icon(icon)
    }
}

impl Symbol {
    /// In a circle, as wide as this. An emoji has its own colors, so it lies on paper with an edge of this color.
    pub fn badge(&self, color: Hsla, size: Pixels, cx: &App) -> Div {
        let circle = div().flex_none().flex().items_center().justify_center().size(size).rounded_full();
        match self {
            Self::Icon(icon) => {
                circle.bg(color).child(icon.size((size * 0.54).round()).plain().text_color(gpui_kit::white()))
            }
            Self::Emoji(emoji) => circle
                .bg(paper(cx))
                .border(px(1.5))
                .border_color(color)
                .child(Picture::new(emoji).size((size * 0.58).round())),
        }
    }
}

/// Behind an emoji.
fn paper(cx: &App) -> Hsla {
    if cx.style().dark { gpui_kit::rgb(0x2b2e36).into() } else { gpui_kit::white() }
}

impl Marker {
    pub fn place(id: Uuid, spot: Spot, icon: impl Into<Symbol>, color: Hsla, name: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        let looks = Looks::Place { icon, color, name: name.into(), has_name: true, is_chosen: false };
        Self { id, spot, accuracy: None, heading: None, looks, is_old: false }
    }

    pub fn chosen(id: Uuid, spot: Spot, icon: impl Into<Symbol>, color: Hsla, name: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        let looks = Looks::Place { icon, color, name: name.into(), has_name: false, is_chosen: true };
        Self { id, spot, accuracy: None, heading: None, looks, is_old: false }
    }

    pub fn photos(id: Uuid, spot: Spot, picture: Option<Arc<RenderImage>>, count: u32) -> Self {
        Self { id, spot, accuracy: None, heading: None, looks: Looks::Photos { picture, count }, is_old: false }
    }

    pub fn is_somebody(&self) -> bool {
        matches!(self.looks, Looks::Person { .. })
    }

    /// It stays where it is, even if others are there too.
    pub fn is_place(&self) -> bool {
        matches!(self.looks, Looks::Place { .. } | Looks::Photos { .. })
    }

    /// So far above its place is its middle.
    pub fn lift(&self) -> f32 {
        match self.looks {
            Looks::Place { is_chosen: true, .. } => PIN * 1.42,
            _ => 0.,
        }
    }

    pub fn home(spot: Spot) -> Self {
        Self { id: Uuid::nil(), spot, accuracy: None, heading: None, looks: Looks::Home, is_old: false }
    }

    /// The corners of where they may be, so that all of it can be in view.
    pub fn reach(&self) -> [Spot; 2] {
        let middle = self.spot.on_map();
        let far = self.accuracy.unwrap_or(0.).clamp(0., 50_000.) * middle.of_a_metre();
        [-far, far].map(|by| World { x: middle.x + by, y: middle.y + by }.spot())
    }

    /// Half as wide as it is on the map.
    pub fn radius(&self, is_small: bool) -> f32 {
        match (&self.looks, is_small) {
            (Looks::Home, _) => 14.,
            (Looks::Place { is_chosen: true, .. }, _) => PIN,
            (Looks::Place { .. }, _) => 13.,
            (Looks::Photos { .. }, _) => 25.,
            (Looks::Person { .. }, true) => 19.,
            (Looks::Person { .. }, false) => 23.,
        }
    }
}

/// Half as wide as the pin of the place that is chosen.
const PIN: f32 = 17.;

/// A new position does not make anybody jump.
const WALK: Duration = Duration::from_millis(1100);

/// A marker on its way from one position to the next.
pub struct Moving {
    pub marker: Marker,
    from: World,
    since: Instant,
}

impl Moving {
    pub fn new(marker: Marker) -> Self {
        Self { from: marker.spot.on_map(), marker, since: Instant::now() - WALK }
    }

    pub fn go(&mut self, marker: Marker) {
        if marker.spot != self.marker.spot {
            (self.from, self.since) = (self.place(), Instant::now());
        }
        self.marker = marker;
    }

    pub fn is_moving(&self) -> bool {
        self.since.elapsed() < WALK
    }

    /// Where it is going, or is already.
    pub fn goal(&self) -> World {
        self.marker.spot.on_map()
    }

    pub fn place(&self) -> World {
        let to = self.marker.spot.on_map();
        let t = (self.since.elapsed().as_secs_f64() / WALK.as_secs_f64()).min(1.);
        let t = t * t * (3. - 2. * t);
        World { x: self.from.x + (to.x - self.from.x) * t, y: self.from.y + (to.y - self.from.y) * t }
    }
}

/// Draws a marker, as wide and high as twice its radius.
pub fn draw(marker: &Marker, radius: Pixels, cx: &App) -> AnyElement {
    let style = cx.style();
    let shadow = vec![BoxShadow::new(px(0.), px(2.), black().opacity(0.32)).blur_radius(px(7.))];
    let circle = div().flex().items_center().justify_center().size(radius * 2.).rounded_full().shadow(shadow);
    match &marker.looks {
        Looks::Home => circle
            .bg(style.colors.accent_ground)
            .border_2()
            .border_color(gpui_kit::white())
            .child(Icon::Home.size(radius).plain().text_color(style.colors.on_accent))
            .into_any_element(),
        Looks::Place { icon, color, is_chosen, .. } => div()
            .relative()
            .size(radius * 2.)
            .when(*is_chosen, |this| {
                let color = *color;
                this.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            let (middle, wide) = (bounds.center(), radius * 0.72);
                            let mut tip = PathBuilder::fill();
                            tip.move_to(middle + point(-wide, radius * 0.62));
                            tip.line_to(middle + point(px(0.), radius * 1.42));
                            tip.line_to(middle + point(wide, radius * 0.62));
                            tip.close();
                            if let Ok(tip) = tip.build() {
                                window.paint_path(tip, color);
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .child(
                circle
                    .absolute()
                    .bg(*color)
                    .when(!is_chosen, |this| this.border_2().border_color(gpui_kit::white()))
                    .map(|this| match icon {
                        Symbol::Icon(icon) => {
                            this.child(icon.size(radius * 1.05).plain().text_color(gpui_kit::white()))
                        }
                        // On a pin there is an edge of its color around the paper.
                        Symbol::Emoji(emoji) => this.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(if *is_chosen { radius * 2. - px(6.) } else { radius * 2. - px(4.) })
                                .rounded_full()
                                .bg(paper(cx))
                                .child(Picture::new(emoji).size((radius * 1.16).round())),
                        ),
                    }),
            )
            .into_any_element(),
        Looks::Photos { picture, count } => div()
            .relative()
            .size(radius * 2.)
            .child(
                div()
                    .size(radius * 2.)
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(style.colors.subtle_hover)
                    .border_2()
                    .border_color(gpui_kit::white())
                    .shadow(vec![BoxShadow::new(px(0.), px(2.), black().opacity(0.32)).blur_radius(px(7.))])
                    .children(
                        picture
                            .clone()
                            .map(|picture| img(picture).size_full().object_fit(ObjectFit::Cover).rounded(px(8.))),
                    ),
            )
            .when(*count > 1, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(px(-7.))
                        .right(px(-9.))
                        .px(px(6.))
                        .rounded_full()
                        .bg(style.colors.accent_ground)
                        .text_caption(&style)
                        .text_color(style.colors.on_accent)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(count.to_string()),
                )
            })
            .into_any_element(),
        Looks::Person { person, name, .. } => circle
            .bg(gpui_kit::white())
            .child(Avatar::new(name.clone()).of(*person).size(radius * 2. - px(6.)))
            .when(marker.is_old, |this| this.opacity(0.62))
            .into_any_element(),
    }
}

/// The name under it.
pub fn label(words: SharedString, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .px(px(9.))
        .py(px(2.))
        .rounded_full()
        .on_glass(glass(px(99.)).thick(0.8).high(0.3))
        .text_caption(&style)
        .text_color(style.colors.text)
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(words)
        .into_any_element()
}
