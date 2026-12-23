use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, BoxShadow, FontWeight, Pixels, SharedString, black, div, px};
use hub_map::{Spot, World};
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText};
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
}

impl Marker {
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
            (Looks::Person { .. }, true) => 19.,
            (Looks::Person { .. }, false) => 23.,
        }
    }
}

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
            .bg(style.colors.accent)
            .border_2()
            .border_color(gpui_kit::white())
            .child(Icon::Home.size(radius).plain().text_color(style.colors.on_accent))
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
        .bg(style.colors.flyout)
        .shadow(vec![BoxShadow::new(px(0.), px(1.), black().opacity(0.25)).blur_radius(px(4.))])
        .text_caption(&style)
        .text_color(style.colors.text)
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(words)
        .into_any_element()
}

/// Whoever is at the same place as others stands next to them, on their right. Circles are their middle and radius.
pub fn beside(others: &[(f32, f32, f32)], (mut x, y, radius): (f32, f32, f32)) -> f32 {
    // They may cover a little of each other. Each step ends further right, so this ends.
    let covers =
        |x: f32| others.iter().find(move |other| (other.0 - x).hypot(other.1 - y) < (other.2 + radius) * 0.72).copied();
    while let Some(other) = covers(x) {
        x = other.0 + (other.2 + radius) * 0.75;
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_at_the_same_place_stand_in_a_row() {
        let mut taken = Vec::new();
        for radius in [14., 23., 23., 14., 19.] {
            let x = beside(&taken, (100., 50., radius));
            assert!(taken.iter().all(|(other, _, r)| x - other >= (r + radius) * 0.72));
            taken.push((x, 50., radius));
        }
        assert_eq!(beside(&taken, (100., 200., 23.)), 100.);
    }
}
