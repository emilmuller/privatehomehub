use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, FontWeight, Hsla, ObjectFit, PathBuilder, Pixels, RenderImage, SharedString, black,
    canvas, div, img, point, px,
};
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
    /// Somewhere to go, as an icon on a disc of this color.
    Place {
        icon: Icon,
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

impl Marker {
    pub fn place(id: Uuid, spot: Spot, icon: Icon, color: Hsla, name: impl Into<SharedString>) -> Self {
        let looks = Looks::Place { icon, color, name: name.into(), has_name: true, is_chosen: false };
        Self { id, spot, accuracy: None, heading: None, looks, is_old: false }
    }

    pub fn chosen(id: Uuid, spot: Spot, color: Hsla, name: impl Into<SharedString>) -> Self {
        let looks = Looks::Place { icon: Icon::Place, color, name: name.into(), has_name: false, is_chosen: true };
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
                    .child(icon.clone().size(radius * 1.05).plain().text_color(gpui_kit::white())),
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
                        .bg(style.colors.accent)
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
        .bg(style.colors.flyout)
        .shadow(vec![BoxShadow::new(px(0.), px(1.), black().opacity(0.25)).blur_radius(px(4.))])
        .text_caption(&style)
        .text_color(style.colors.text)
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(words)
        .into_any_element()
}

/// How far below its marker a name is.
pub const BELOW: f32 = 3.;

/// Whether there is room for the name of each marker. The later ones lie on top of the others, so theirs count more. Each
/// is its circle, how many letters its name has, and whether the name has to be there.
pub fn has_room(all: &[((f32, f32, f32), usize, bool)]) -> Vec<bool> {
    // Left, top, right and bottom.
    let mut taken: Vec<[f32; 4]> = Vec::new();
    let mut room = vec![false; all.len()];
    for (place, &((x, y, radius), letters, must)) in all.iter().enumerate().rev() {
        let (half, top) = (letters as f32 * 3.2 + 9., y + radius + BELOW);
        let name = [x - half, top, x + half, top + 20.];
        let covers =
            |other: &[f32; 4]| other[0] < name[2] && name[0] < other[2] && other[1] < name[3] && name[1] < other[3];
        room[place] = letters > 0 && (must || !taken.iter().any(covers));
        if room[place] {
            taken.push(name);
        }
        // The corners of a circle are empty.
        let wide = radius * 0.85;
        taken.push([x - wide, y - wide, x + wide, y + wide]);
    }
    room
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
    fn names_do_not_cover_each_other() {
        let school = ((100., 100., 13.), 15, false);
        let rose = |x, y| ((x, y, 23.), 4, true);
        assert_eq!(has_room(&[school, rose(100., 300.)]), [true, true]);
        assert_eq!(has_room(&[school, rose(120., 95.)]), [false, true]);
        assert_eq!(has_room(&[school, ((110., 105., 13.), 10, false)]), [false, true]);
        assert_eq!(has_room(&[school, ((100., 100., 25.), 0, false)]), [false, false]);
    }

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
