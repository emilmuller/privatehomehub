use std::{
    cell::Cell as Shared,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, Corners, CursorStyle, Entity, EventEmitter, Global,
    MouseButton, MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Point, RenderImage, Role, ScrollDelta,
    ScrollEvent, SharedString, Subscription, Window, canvas, div, point, px, quad, rgb, size,
};
use hub_map::{Lettering, Tile, World};
use hub_ui::{ActiveStyle, Icon, StyledText, progress_ring};
use uuid::Uuid;

use crate::{
    Pieces,
    camera::{FARTHEST, Flight, Look},
    cells::{Cell, Cells, HasCells, palette, place},
    marker::{self, Looks, Marker, Moving},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapEvent {
    /// Somebody clicked on a marker.
    Picked(Uuid),
    /// Somebody clicked on a map that is only to look at.
    Opened,
}

impl EventEmitter<MapEvent> for MapView {}

/// A map. As large as what it is put in.
pub struct MapView {
    pieces: Entity<Pieces>,
    cells: Cells,
    look: Option<Look>,
    flight: Option<Flight>,
    /// The size it had when it was drawn last, in pixels of the layout.
    size: Rc<Shared<(f32, f32)>>,
    markers: Vec<Moving>,
    /// It keeps everybody in view, until somebody moves it.
    follows: bool,
    /// Only one of them, instead of everybody.
    leading: Option<Uuid>,
    /// Only to look at.
    is_still: bool,
    covered: (f32, f32),
    radius: Pixels,
    /// How near it goes for a single marker.
    closest: f64,
    grabbed: Option<Point<Pixels>>,
    /// How fast it was moved when it was let go, in pixels a second.
    speed: (f32, f32),
    last_move: Instant,
    last_frame: Instant,
    _changes: Subscription,
}

impl HasCells for MapView {
    fn cells(&mut self) -> &mut Cells {
        &mut self.cells
    }
}

struct Letters(Lettering);

impl Global for Letters {}

fn letters(cx: &mut App) -> Lettering {
    if let Some(Letters(letters)) = cx.try_global::<Letters>() {
        return letters.clone();
    }
    let (regular, strong) = hub_ui::font_for_pictures();
    let letters = Lettering::new(regular, strong).expect("the fonts of the app are fonts");
    cx.set_global(Letters(letters.clone()));
    letters
}

/// How long it takes until a map that was let go of has come to a stop.
const SLIDE: f32 = 5.;
/// A wheel with steps moves this much of a level with each of them.
const STEP: f64 = 0.55;
/// Narrower than this, faces are smaller.
const SMALL: f32 = 420.;

impl MapView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let pieces = Pieces::of(cx);
        let changes = cx.observe(&pieces, |_, _, cx| cx.notify());
        cx.on_release(|this, cx| this.cells.let_go(cx)).detach();
        Self {
            pieces,
            cells: Cells::new(cx.style().dark),
            look: None,
            flight: None,
            size: Rc::default(),
            markers: Vec::new(),
            follows: true,
            leading: None,
            is_still: false,
            covered: (0., 0.),
            radius: px(0.),
            closest: 15.4,
            grabbed: None,
            speed: (0., 0.),
            last_move: Instant::now(),
            last_frame: Instant::now(),
            _changes: changes,
        }
    }

    /// One that nobody can move. A click on it is a [`MapEvent::Opened`].
    pub fn still(mut self) -> Self {
        self.is_still = true;
        self
    }

    pub fn rounded(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    /// Something lies over the map, so wide on its left and so high at its top. Whoever should be in view goes next to
    /// it.
    pub fn set_covered(&mut self, left: f32, top: f32) {
        self.covered = (left, top);
    }

    /// Puts these on the map. Those that are there already go to their new place.
    pub fn set_markers(&mut self, markers: Vec<Marker>, cx: &mut Context<Self>) {
        if self.markers.len() == markers.len() && self.markers.iter().zip(&markers).all(|(a, b)| a.marker == *b) {
            return;
        }
        let mut before = std::mem::take(&mut self.markers);
        self.markers = markers
            .into_iter()
            .map(|marker| match before.iter().position(|moving| moving.marker.id == marker.id) {
                Some(place) => {
                    let mut moving = before.swap_remove(place);
                    moving.go(marker);
                    moving
                }
                None => Moving::new(marker),
            })
            .collect();
        cx.notify();
    }

    /// Goes to somebody and stays with them.
    pub fn lead_to(&mut self, marker: Uuid, cx: &mut Context<Self>) {
        (self.leading, self.follows) = (Some(marker), true);
        cx.notify();
    }

    /// Shows everybody again.
    pub fn show_all(&mut self, cx: &mut Context<Self>) {
        (self.leading, self.follows) = (None, true);
        cx.notify();
    }

    pub fn leading(&self) -> Option<Uuid> {
        self.leading.filter(|_| self.follows)
    }

    fn is_shown(&self) -> bool {
        self.size.get().0 > 1. && self.size.get().1 > 1.
    }

    /// Where it is, or is going to.
    fn goal(&self) -> Option<Look> {
        self.flight.map(|flight| flight.to).or(self.look)
    }

    fn fly(&mut self, to: Look, cx: &mut Context<Self>) {
        self.speed = (0., 0.);
        self.flight = match self.look {
            Some(look) if !cx.reduce_motion() => Some(Flight::new(look, to)),
            _ => {
                self.look = Some(to);
                None
            }
        };
        cx.notify();
    }

    /// Keeps those in view who should be, without moving more than it has to.
    fn follow(&mut self, scale: f32, cx: &mut Context<Self>) {
        if !self.follows || !self.is_shown() {
            return;
        }
        let shown: Vec<&Marker> = self.markers.iter().map(|moving| &moving.marker).collect();
        let led: Vec<_> = shown.iter().filter(|marker| Some(marker.id) == self.leading).collect();
        let spots: Vec<_> = match led.as_slice() {
            // The home is only of interest as long as it is not on the other side of the country.
            [] => {
                let people = shown.iter().filter(|marker| marker.looks != Looks::Home);
                let people: Vec<_> = people.flat_map(|marker| marker.reach()).collect();
                let home = shown.iter().find(|marker| marker.looks == Looks::Home).map(|marker| marker.spot);
                let near = home.filter(|home| people.iter().all(|spot| spot.distance(*home) < 60_000.));
                people.into_iter().chain(near).collect()
            }
            led => led.iter().flat_map(|marker| marker.reach()).collect(),
        };
        let size = self.size.get();
        // In a narrow window there is no room next to it.
        let covered = if self.covered.0 < size.0 * 0.45 { self.covered.0 } else { 0. };
        let Some(best) = Look::around(&spots, (size.0 - covered, size.1), self.closest) else {
            // The whole world, for as long as nobody is anywhere.
            self.look = self.look.or(Some(Look { center: World { x: 0.5, y: 0.4 }, zoom: FARTHEST }.sharp(scale)));
            return;
        };
        let best = best.sharp(scale).moved((covered / 2., 0.));
        let Some(now) = self.goal() else {
            self.look = Some(best);
            return;
        };
        let is_right = now.sees(&spots, size, (covered, self.covered.1)) && (best.zoom - now.zoom).abs() < 1.1;
        if !is_right {
            self.fly(best, cx);
        }
    }

    /// One frame further, for everything that moves by itself. Returns whether there is more to come.
    fn step(&mut self, scale: f32) -> bool {
        let time = self.last_frame.elapsed().as_secs_f32().min(0.05);
        self.last_frame = Instant::now();
        if let Some(flight) = self.flight {
            self.look = Some(flight.now());
            if flight.is_over() {
                self.look = Some(flight.to);
                self.flight = None;
            }
        }
        if self.grabbed.is_none() && self.speed != (0., 0.) {
            let slower = (-SLIDE * time).exp();
            self.look = self.look.map(|look| look.moved((self.speed.0 * time, self.speed.1 * time)));
            self.speed = (self.speed.0 * slower, self.speed.1 * slower);
            if self.speed.0.hypot(self.speed.1) < 12. {
                self.speed = (0., 0.);
            }
        }
        if self.flight.is_none() {
            self.look = self.look.map(|look| look.sharp(scale));
        }
        self.flight.is_some() || self.speed != (0., 0.) || self.markers.iter().any(Moving::is_moving)
    }

    // What people do with it

    fn zoom(&mut self, by: f64, at: Option<(f32, f32)>, scale: f32, cx: &mut Context<Self>) {
        let (Some(look), Some(goal)) = (self.look, self.goal()) else { return };
        let size = self.size.get();
        let at = at.unwrap_or((size.0 / 2., size.1 / 2.));
        let to = goal.zoomed(by, at, size).sharp(scale);
        self.follows = false;
        self.speed = (0., 0.);
        self.flight = Some(Flight::quick(look, to));
        cx.notify();
    }

    fn wheel(&mut self, event: &ScrollEvent, origin: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let at = event.position - origin;
        let at = (f32::from(at.x), f32::from(at.y));
        match event.delta {
            ScrollDelta::Lines(by) | ScrollDelta::Pages(by) => {
                self.zoom(f64::from(by.y).clamp(-3., 3.) * STEP, Some(at), scale, cx);
            }
            // Fingers move it directly.
            ScrollDelta::Pixels(pixels) => {
                self.follows = false;
                self.flight = None;
                let by = f64::from(f32::from(pixels.y)) / 130.;
                self.look = self.look.map(|look| look.zoomed(by, at, self.size.get()));
                cx.notify();
            }
        }
    }

    fn grab(&mut self, event: &MouseDownEvent, origin: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        if event.click_count == 2 {
            let at = event.position - origin;
            return self.zoom(1., Some((f32::from(at.x), f32::from(at.y))), scale, cx);
        }
        (self.grabbed, self.speed, self.flight) = (Some(event.position), (0., 0.), None);
        self.last_move = Instant::now();
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(before) = self.grabbed else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.let_go(cx);
        }
        let by = event.position - before;
        let by = (f32::from(by.x), f32::from(by.y));
        // A click that shakes a little is still a click.
        if self.follows && by.0.hypot(by.1) < 3. {
            return;
        }
        self.follows = false;
        self.grabbed = Some(event.position);
        self.look = self.look.map(|look| look.moved(by));
        let time = self.last_move.elapsed().as_secs_f32().max(0.004);
        self.last_move = Instant::now();
        let blend = |old: f32, new: f32| old * 0.6 + new / time * 0.4;
        self.speed = (blend(self.speed.0, by.0), blend(self.speed.1, by.1));
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if self.grabbed.take().is_some() {
            // Whoever holds it still before letting go wants it to stay there.
            if self.last_move.elapsed() > Duration::from_millis(60) || cx.reduce_motion() {
                self.speed = (0., 0.);
            }
            self.last_frame = Instant::now();
            cx.notify();
        }
    }

    // Drawing

    /// The pictures for what is in view, and orders for those that are missing.
    fn pictures(&mut self, look: Look, scale: f32, cx: &mut Context<Self>) -> Vec<(Tile, Arc<RenderImage>)> {
        let size = self.size.get();
        let goal = self.goal().unwrap_or(look).sharp(scale);
        let frame = goal.frame(size, scale);
        let pixels = (512. * (goal.zoom - goal.zoom.floor()).exp2() * f64::from(scale)).round() as u32;
        let tiles = frame.tiles();
        let map = self.pieces.read(cx).map();

        // The rough map is quick to get, and better than nothing until the detailed one is there.
        let mut wanted: Vec<Tile> = tiles.clone();
        if goal.zoom >= 12. {
            wanted.extend(tiles.iter().map(|tile| tile.above(11)));
        }
        self.pieces.update(cx, |pieces, cx| pieces.want(wanted, cx));

        let mut sharp = Vec::new();
        let mut is_whole = true;
        for tile in &tiles {
            let cell = Cell { tile: *tile, pixels };
            match self.cells.get(cell) {
                Some(image) => sharp.push((*tile, image)),
                None => {
                    is_whole = false;
                    self.cells.want(cell, scale, &map, cx);
                    let is_here = |tile: &Tile| map.has(hub_map::Piece::with(tile.above(Tile::CLOSEST)));
                    let rough = [11, 8, 4].map(|z| tile.above(z));
                    if !is_here(tile)
                        && let Some(rough) = rough.into_iter().find(is_here)
                    {
                        self.cells.want(Cell { tile: rough, pixels: (512. * scale) as u32 }, scale, &map, cx);
                    }
                }
            }
        }
        if is_whole && self.flight.is_none() {
            return sharp;
        }
        let is_sharp = |cell: &Cell| cell.pixels == pixels && tiles.contains(&cell.tile);
        let others = self.cells.all().into_iter().filter(|(cell, _)| !is_sharp(cell));
        others.map(|(cell, image)| (cell.tile, image)).chain(sharp).collect()
    }

    /// The middle and the radius of every marker in the window. Whoever is at the same place stands next to the others.
    fn circles(&self, look: Look) -> Vec<(f32, f32, f32)> {
        let size = self.size.get();
        let frame = look.frame(size, 1.);
        let mut circles = Vec::new();
        for moving in &self.markers {
            let radius = moving.marker.radius(size.0 < SMALL);
            let (x, y) = frame.place(moving.place());
            circles.push((marker::beside(&circles, (x, y, radius)), y, radius));
        }
        circles
    }

    fn markers(&self, circles: &[(f32, f32, f32)], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let size = self.size.get();
        let is_small = size.0 < SMALL;
        let people = self.markers.iter().filter(|moving| moving.marker.looks != Looks::Home).count();
        let mut drawn = Vec::new();
        for (moving, &(x, y, radius)) in self.markers.iter().zip(circles) {
            let marker = &moving.marker;
            if x < -60. || y < -60. || x > size.0 + 60. || y > size.1 + 60. {
                continue;
            }
            let (id, is_still) = (marker.id, self.is_still);
            let words = match &marker.looks {
                Looks::Person { name, words, .. } => format!("{name}, {words}").into(),
                Looks::Home => SharedString::from("Home"),
            };
            let face = div()
                .id(("marker", id.as_u128() as u64))
                .role(Role::Button)
                .aria_label(words)
                .absolute()
                .left(px(x - radius))
                .top(px(y - radius))
                .size(px(radius * 2.))
                .rounded_full()
                .child(marker::draw(marker, px(radius), cx))
                .when(!is_still && marker.looks != Looks::Home, |this| {
                    this.cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.lead_to(id, cx);
                            cx.emit(MapEvent::Picked(id));
                        }),
                    )
                });
            drawn.push(face.into_any_element());
            if let Looks::Person { words, .. } = &marker.looks
                && (!is_small || people > 1)
            {
                // Wider than any name, so that its middle is below the face.
                let label = div()
                    .absolute()
                    .left(px(x - 90.))
                    .top(px(y + radius + 3.))
                    .w(px(180.))
                    .flex()
                    .justify_center()
                    .child(marker::label(words.clone(), cx));
                drawn.push(label.into_any_element());
            }
        }
        drawn
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let sheet = || {
            div()
                .flex()
                .flex_col()
                .rounded(px(10.))
                .overflow_hidden()
                .bg(c.flyout)
                .border_1()
                .border_color(c.flyout_border)
                .shadow(vec![gpui_kit::BoxShadow::new(px(0.), px(2.), c.shadow).blur_radius(px(8.))])
        };
        let button = |id: &'static str, icon: Icon, name: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(34.))
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icon.size(px(16.)).text_color(c.text))
        };
        let step = |by: f64| {
            cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, window: &mut Window, cx| {
                this.zoom(by, None, window.scale_factor(), cx);
            })
        };
        let has_people = self.markers.iter().any(|moving| moving.marker.looks != Looks::Home);
        div()
            .absolute()
            .right(px(14.))
            .bottom(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when((!self.follows || self.leading.is_some()) && has_people, |this| {
                this.child(
                    sheet().child(
                        button("all", Icon::Named("target"), "Show everybody")
                            .on_click(cx.listener(|this, _, _, cx| this.show_all(cx))),
                    ),
                )
            })
            .child(
                sheet()
                    .child(button("closer", Icon::Add, "Closer").on_click(step(1.)))
                    .child(div().h(px(1.)).bg(c.divider))
                    .child(button("further", Icon::Named("minus"), "Further away").on_click(step(-1.))),
            )
            .into_any_element()
    }

    /// Says why there is nothing to see yet. The hub fetches each part of the world only once.
    fn waits(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let words = match self.pieces.read(cx).is_stuck() {
            true => "The map cannot be fetched right now. The app keeps trying.",
            false => "Fetching this part of the map",
        };
        let appear = Animation::new(Duration::from_millis(600));
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .text_body(&style)
            .text_color(style.colors.text_secondary)
            .child(progress_ring("map-waits", px(16.), cx))
            .child(words)
            // Not for something that is there in a moment.
            .with_animation("map-waits-words", appear, |this, t| this.opacity(((t - 0.5) * 2.).clamp(0., 1.)))
            .into_any_element()
    }

    /// Those who made the map ask for this, and they deserve it.
    fn thanks(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        div()
            .id("map-by")
            .absolute()
            .left(px(8.))
            .bottom(px(7.))
            .px(px(6.))
            .py(px(1.))
            .rounded(px(6.))
            .bg(style.colors.flyout.opacity(0.66))
            .text_caption(&style)
            .text_size(px(10.5))
            .line_height(px(14.))
            .text_color(style.colors.text_secondary)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| {
                cx.stop_propagation();
                cx.open_url("https://www.openstreetmap.org/copyright");
            })
            .child("© OpenStreetMap")
            .into_any_element()
    }
}

/// What lies between the map and the faces: how sure a position is, and where somebody is going.
struct Under {
    x: f32,
    y: f32,
    radius: f32,
    /// Where they really are, when there is somebody else at the same place.
    spot: (f32, f32),
    /// In pixels.
    unsure: f32,
    heading: Option<f64>,
}

impl Render for MapView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        self.cells.follow_light(cx);
        self.follow(scale, cx);
        if self.step(scale) {
            window.request_animation_frame();
        }
        let style = cx.style();
        let ground = rgb(palette(style.dark).land());
        let mut pictures = Vec::new();
        let mut names = None;
        let mut markers = Vec::new();
        let mut under = Vec::new();
        let size_now = self.size.get();
        let look = self.look.filter(|_| self.is_shown());
        if let Some(look) = look {
            pictures = self.pictures(look, scale, cx);
            if self.flight.is_none() {
                let (map, arrived) = (self.pieces.read(cx).map(), self.pieces.read(cx).arrived());
                let letters = letters(cx);
                self.cells.name(look, size_now, scale, (&map, arrived), &letters, cx);
            }
            names = self.cells.names();
            let circles = self.circles(look);
            markers = self.markers(&circles, cx);
            let frame = look.frame(size_now, 1.);
            under = self
                .markers
                .iter()
                .zip(circles)
                .filter(|(moving, _)| moving.marker.looks != Looks::Home)
                .map(|(moving, (x, y, radius))| {
                    let place = moving.place();
                    let unsure = moving.marker.accuracy.unwrap_or(0.) * place.of_a_metre() * frame.world();
                    Under {
                        spot: frame.place(place),
                        x,
                        y,
                        radius,
                        unsure: unsure as f32,
                        heading: moving.marker.heading,
                    }
                })
                .collect();
        }
        let waits = (look.is_some() && pictures.is_empty() && !self.is_still).then(|| self.waits(cx));
        let (radius, accent) = (self.radius, style.colors.accent);
        let frame = look.map(|look| look.frame(size_now, scale));
        let size_then = self.size.clone();
        let this = cx.weak_entity();
        let map = canvas(
            move |bounds, _, cx| {
                let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if size_then.replace(now) != now {
                    // The first time nobody knows how large it is.
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            },
            move |bounds, (), window, _| {
                let corners = Corners::all(radius);
                let flat = |color| quad(bounds, corners, color, px(0.), color, gpui_kit::BorderStyle::Solid);
                window.paint_quad(flat(gpui_kit::Hsla::from(ground)));
                let Some(frame) = frame else { return };
                // Whole pixels, or it would be blurred.
                let snap = |at: f32| (at * scale).round() / scale;
                let at = |(x, y): (f32, f32)| {
                    point(px(snap(f32::from(bounds.origin.x) + x)), px(snap(f32::from(bounds.origin.y) + y)))
                };
                for (tile, image) in pictures {
                    let (from, to) = place(&frame, tile);
                    let square = Bounds::from_corners(at(from), at(to));
                    let _ = window.paint_image(bounds, square, corners, image, 0, false);
                }
                if let Some(names) = names {
                    let grown = (frame.zoom - names.frame.zoom).exp2() as f32;
                    let corner = frame.place(names.frame.spot(0., 0.));
                    let (wide, high) = (names.frame.width * grown, names.frame.height * grown);
                    let corner = at(corner);
                    let picture = names.image.size(0);
                    let exact = if (grown - 1.).abs() < 1e-4 {
                        size(px(picture.width.0 as f32 / scale), px(picture.height.0 as f32 / scale))
                    } else {
                        size(px(wide), px(high))
                    };
                    let _ = window.paint_image(bounds, Bounds::new(corner, exact), corners, names.image, 0, false);
                }
                for Under { spot, x, y, radius, unsure, heading } in under {
                    let middle = bounds.origin + point(px(x), px(y));
                    if unsure > radius {
                        let spot = bounds.origin + point(px(spot.0), px(spot.1));
                        let around = Bounds::centered_at(spot, size(px(unsure * 2.), px(unsure * 2.)));
                        window.paint_quad(quad(
                            around,
                            Corners::all(px(unsure)),
                            accent.opacity(0.13),
                            px(1.2),
                            accent.opacity(0.42),
                            gpui_kit::BorderStyle::Solid,
                        ));
                    }
                    if let Some(heading) = heading {
                        // A small beak on the edge of the face.
                        let (sin, cos) = (heading as f32).to_radians().sin_cos();
                        let reach = |out: f32, aside: f32| {
                            middle + point(px(sin * out + cos * aside), px(-cos * out + sin * aside))
                        };
                        let mut beak = PathBuilder::fill();
                        beak.move_to(reach(radius + 9., 0.));
                        beak.line_to(reach(radius - 3., 9.));
                        beak.line_to(reach(radius - 3., -9.));
                        beak.close();
                        if let Ok(beak) = beak.build() {
                            window.paint_path(beak, gpui_kit::white());
                        }
                    }
                }
            },
        )
        .size_full();

        let origin = Rc::new(Shared::new(Point::<Pixels>::default()));
        let is_grabbed = self.grabbed.is_some();
        let (at_wheel, at_grab, at_paint) = (origin.clone(), origin.clone(), origin);
        div()
            .id("map")
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded(self.radius)
            .child(canvas(move |bounds, _, _| at_paint.set(bounds.origin), |_, _, _, _| {}).absolute().inset_0())
            .child(map)
            .children(waits)
            .children(markers)
            .child(self.thanks(cx))
            .map(|this| match self.is_still {
                true => this.cursor_pointer().on_click(cx.listener(|_, _, _, cx| cx.emit(MapEvent::Opened))),
                false => this
                    .cursor(if is_grabbed { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
                    .on_scroll(cx.listener(move |this, event, window, cx| {
                        this.wheel(event, at_wheel.get(), window.scale_factor(), cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| {
                            this.grab(event, at_grab.get(), window.scale_factor(), cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event, _, cx| this.drag(event, cx)))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
                    .child(self.buttons(cx)),
            })
    }
}

/// So that the map can be put anywhere in the world without a marker, such as at home.
impl MapView {
    pub fn go_to(&mut self, spot: hub_map::Spot, zoom: f64, cx: &mut Context<Self>) {
        let center: World = spot.on_map();
        self.fly(Look { center, zoom }, cx);
    }
}
