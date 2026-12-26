use std::{
    cell::Cell as Shared,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, AnyView, App, Bounds, Context, Corners, CursorStyle, Div, Entity,
    EventEmitter, Global, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point,
    RenderImage, Role, ScrollDelta, ScrollEvent, SharedString, Subscription, Task, Window, canvas, div, point, px,
    quad, rgb, size,
};
use hub_map::{Lettering, Sight, Spot, Tile, World};
use hub_ui::{
    ActiveStyle, Icon, OnGlass, StyledText, capsule,
    motion::{Leaving, Rise},
    progress_ring, raised, takes_steps,
};
use uuid::Uuid;

use crate::{
    Pieces,
    camera::{FARTHEST, Flight, Look},
    cells::{Cell, Cells, HasCells, Naming, palette, place},
    marker::{self, Looks, Marker, Moving, Tag, Wanted},
};

#[derive(Debug, Clone, PartialEq)]
pub enum MapEvent {
    /// Somebody clicked on a marker.
    Picked(Uuid),
    /// Somebody clicked on a map that is only to look at.
    Opened,
    /// Somebody clicked where there is no marker. On something that has an icon there, or else just on the map.
    Clicked(Spot, Option<Sight>),
    /// A right click, at this point of the window. On a marker, on something with an icon, or else just on the map.
    Asked { marker: Option<Uuid>, spot: Spot, sight: Option<Sight>, at: Point<Pixels> },
    /// Another part of the map is in view, and it has come to rest.
    Moved,
}

impl EventEmitter<MapEvent> for MapView {}

/// A map. As large as what it is put in.
pub struct MapView {
    pieces: Entity<Pieces>,
    cells: Cells,
    look: Option<Look>,
    flight: Option<Flight>,
    /// Whether there are pictures for all of the way.
    is_prepared: bool,
    /// The size it had when it was drawn last, in pixels of the layout.
    size: Rc<Shared<(f32, f32)>>,
    markers: Vec<Moving>,
    /// What stands at one of the markers and tells more about it.
    card: Option<(Uuid, AnyView)>,
    /// It waits until the map is nearly there.
    is_card_open: bool,
    /// The one before it, at the place where it was.
    last_card: Option<LastCard>,
    /// How high the card was when it was drawn last.
    card_height: Rc<Shared<f32>>,
    /// It keeps everybody in view, until somebody moves it.
    follows: bool,
    /// Only one of them, instead of everybody.
    leading: Option<Uuid>,
    /// Only to look at.
    is_still: bool,
    covered: (f32, f32),
    /// Without one it goes up to the edges of a window.
    radius: Option<Pixels>,
    /// How near it goes for a single marker.
    closest: f64,
    grabbed: Option<Point<Pixels>>,
    /// Whether it was moved since then. If not, it was a click.
    is_moved: bool,
    /// Waits for a moment, because it may become a double click.
    click: Task<()>,
    /// Whether the mouse is on something with an icon.
    is_on_sight: bool,
    /// What [`MapEvent::Moved`] was about.
    told: Option<Look>,
    /// How fast it was moved when it was let go, in pixels a second.
    speed: (f32, f32),
    last_move: Instant,
    last_frame: Instant,
    _changes: Subscription,
}

/// A card that was closed, or whose place is not what somebody looks at any more.
struct LastCard {
    view: AnyView,
    marker: Marker,
    leaving: Leaving,
}

/// A picture of a part of the map.
type Piece = (Tile, Arc<RenderImage>);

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
/// How long after a click a second one makes it a double click.
const DOUBLE: Duration = Duration::from_millis(230);
/// How close it goes for a single place.
const VISIT: f64 = 16.6;
/// How wide the card at a marker is, how far from the marker, and how far from the edge of the map.
const CARD: f32 = 300.;
const OPENING: Duration = Duration::from_millis(170);
const CARD_RADIUS: Pixels = px(12.);
const GAP: f32 = 8.;
const EDGE: f32 = 8.;
/// After this much of the time that a journey takes, the card of the place where it goes opens.
const NEARLY: f64 = 0.55;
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
            is_prepared: false,
            size: Rc::default(),
            markers: Vec::new(),
            card: None,
            is_card_open: false,
            last_card: None,
            card_height: Rc::default(),
            follows: true,
            leading: None,
            is_still: false,
            covered: (0., 0.),
            radius: Some(px(0.)),
            closest: 15.4,
            is_moved: false,
            click: Task::ready(()),
            is_on_sight: false,
            told: None,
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
        self.radius = Some(radius);
        self
    }

    /// It goes up to the edges of the window, and its corners are those of the window.
    pub fn whole_page(mut self) -> Self {
        self.radius = None;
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

    /// Puts something at the marker with this id, which stays there while the map moves. What was at another marker
    /// closes there. Give it before the markers, and as a view of its own for every marker, because both can be seen for a
    /// moment.
    pub fn set_card(&mut self, card: Option<(Uuid, AnyView)>, cx: &mut Context<Self>) {
        if self.card.as_ref().map(|(id, _)| id) != card.as_ref().map(|(id, _)| id) {
            let last = std::mem::replace(&mut self.card, card).filter(|_| self.is_card_open);
            if let Some((id, view)) = last
                && let Some(moving) = self.markers.iter().find(|moving| moving.marker.id == id)
            {
                self.last_card = Some(LastCard { view, marker: moving.marker.clone(), leaving: Leaving::now() });
            }
            self.is_card_open = false;
            cx.notify();
        }
    }

    /// Goes there, unless it is in view already.
    pub fn visit(&mut self, spots: &[Spot], cx: &mut Context<Self>) {
        self.visit_within(spots, VISIT, cx);
    }

    /// The same, but no closer than this.
    pub fn visit_within(&mut self, spots: &[Spot], closest: f64, cx: &mut Context<Self>) {
        (self.leading, self.follows) = (None, false);
        let size = if self.is_shown() { self.size.get() } else { (900., 700.) };
        let Some(best) = Look::around(spots, size, closest) else { return };
        // A card at the marker needs more room above it than there is below.
        let lower = if self.card.is_some() { (size.1 * 0.16).min(140.) } else { 0. };
        let best = best.moved((0., lower)).filling(size, 1.);
        // Somebody who looks closer stays that close.
        let is_seen = |now: &Look| now.sees(spots, size, self.covered) && now.zoom > best.zoom - 1.2;
        if !self.goal().is_some_and(|now| is_seen(&now)) {
            self.fly(best, cx);
        }
    }

    /// What is in the middle, and how close it looks. `None` before it was drawn for the first time.
    pub fn center(&self) -> Option<(Spot, f64)> {
        self.goal().map(|look| (look.center.spot(), look.zoom))
    }

    /// The corners of what is in view, in the south-west and in the north-east.
    pub fn corners(&self) -> Option<(Spot, Spot)> {
        let frame = self.goal().filter(|_| self.is_shown())?.frame(self.size.get(), 1.);
        Some((frame.spot(0., frame.height).spot(), frame.spot(frame.width, 0.).spot()))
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
        let is_rolling = self.speed != (0., 0.) || self.flight.is_some_and(|flight| flight.passed() > 0.);
        (self.speed, self.is_prepared) = ((0., 0.), false);
        self.flight = match self.look {
            Some(look) if !cx.reduce_motion() => Some(Flight::new(look, to, self.size.get(), is_rolling)),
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
                let people = shown.iter().filter(|marker| marker.is_somebody());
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
        let best = best.sharp(scale).moved((covered / 2., 0.)).filling(size, scale);
        let Some(now) = self.goal() else {
            self.look = Some(best);
            return;
        };
        let is_right = now.sees(&spots, size, (covered, self.covered.1)) && (best.zoom - now.zoom).abs() < 1.1;
        // At the edge of the world it cannot be any better.
        if !is_right && !now.is_like(&best) {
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
        // Also when the window grows, or somebody pushes the map over its edge.
        if self.is_shown() {
            let size = self.size.get();
            self.look = self.look.map(|look| look.filling(size, scale));
        }
        self.flight.is_some()
            || self.speed != (0., 0.)
            || self.cells.is_appearing()
            || self.markers.iter().any(Moving::is_moving)
    }

    // What people do with it

    fn zoom(&mut self, by: f64, at: Option<(f32, f32)>, scale: f32, cx: &mut Context<Self>) {
        let (Some(look), Some(goal)) = (self.look, self.goal()) else { return };
        let size = self.size.get();
        let at = at.unwrap_or((size.0 / 2., size.1 / 2.));
        let to = goal.zoomed(by, at, size, scale).sharp(scale).filling(size, scale);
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
                self.look = self.look.map(|look| look.zoomed(by, at, self.size.get(), scale));
                cx.notify();
            }
        }
    }

    fn grab(&mut self, event: &MouseDownEvent, origin: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        if event.click_count == 2 {
            self.click = Task::ready(());
            let at = event.position - origin;
            return self.zoom(1., Some((f32::from(at.x), f32::from(at.y))), scale, cx);
        }
        (self.grabbed, self.speed, self.flight) = (Some(event.position), (0., 0.), None);
        (self.last_move, self.is_moved) = (Instant::now(), event.click_count > 1);
        cx.notify();
    }

    /// The thing with an icon or a name at this point of the window.
    fn sight_at(&self, at: Point<Pixels>) -> Option<Sight> {
        let (names, look) = (self.cells.names()?, self.look?);
        let spot = look.frame(self.size.get(), 1.).spot(f32::from(at.x), f32::from(at.y));
        // Until the names are written anew, they grow along with the map.
        let (x, y) = names.frame.place(spot);
        names.sights.iter().rev().find(|sight| sight.is_at(x, y)).cloned()
    }

    fn ask(&mut self, position: Point<Pixels>, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(look) = self.look else { return };
        let at = position - origin;
        let spot = look.frame(self.size.get(), 1.).spot(f32::from(at.x), f32::from(at.y)).spot();
        cx.emit(MapEvent::Asked { marker: None, spot, sight: self.sight_at(at), at: position });
    }

    fn click(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(look) = self.look else { return };
        let spot = look.frame(self.size.get(), 1.).spot(f32::from(at.x), f32::from(at.y)).spot();
        let sight = self.sight_at(at);
        self.click = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DOUBLE).await;
            let _ = this.update(cx, |_, cx| cx.emit(MapEvent::Clicked(spot, sight)));
        });
    }

    fn drag(&mut self, event: &MouseMoveEvent, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(before) = self.grabbed else {
            let is_on_sight = self.sight_at(event.position - origin).is_some();
            if is_on_sight != self.is_on_sight {
                self.is_on_sight = is_on_sight;
                cx.notify();
            }
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.let_go(cx);
        }
        let by = event.position - before;
        let by = (f32::from(by.x), f32::from(by.y));
        // A click that shakes a little is still a click.
        if !self.is_moved && by.0.hypot(by.1) < 3. {
            return;
        }
        (self.follows, self.is_moved) = (false, true);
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

    /// The pictures for what is in view, and orders for those that are missing. In groups from the back to the front, with
    /// how much there is of each, from 0 to 1.
    fn pictures(&mut self, look: Look, scale: f32, cx: &mut Context<Self>) -> Vec<(f32, Vec<Piece>)> {
        let size = self.size.get();
        let goal = self.goal().unwrap_or(look).sharp(scale).filling(size, scale);
        let frame = goal.frame(size, scale);
        let pixels = (512. * (goal.zoom - goal.zoom.floor()).exp2() * f64::from(scale)).round() as u32;
        let tiles = frame.tiles();
        let map = self.pieces.read(cx).map();

        // On the way there, coarser ones are enough. They are drawn before it sets off.
        let mut passed: Vec<Tile> = Vec::new();
        for stop in self.flight.iter().flat_map(Flight::stops) {
            let coarser = Look { zoom: (stop.zoom - 1.).max(0.), ..stop };
            for tile in stop.filling(size, scale).frame(size, scale).tiles() {
                let tile = tile.above(coarser.zoom.floor() as u8);
                if !passed.contains(&tile) {
                    passed.push(tile);
                }
            }
        }

        // The rough map is quick to get, and better than nothing until the detailed one is there.
        let mut wanted: Vec<Tile> = passed.iter().chain(&tiles).copied().collect();
        for (from, z) in [(15., Tile::STREETS), (12., 11)] {
            if goal.zoom >= from {
                wanted.extend(tiles.iter().map(|tile| tile.above(z)));
            }
        }
        self.pieces.update(cx, |pieces, cx| {
            pieces.want(wanted, cx);
            if goal.zoom >= 15.5 && !self.is_still {
                pieces.want_towns(tiles.iter().copied(), cx);
            }
        });

        let mut is_ready = true;
        for tile in passed {
            let cell = Cell { tile, pixels: 512 };
            self.cells.want(cell, 1., &map, cx);
            is_ready &= self.cells.get(cell).is_some();
        }
        if self.flight.as_mut().is_some_and(|flight| flight.set_off(is_ready)) {
            self.is_prepared = is_ready;
        }

        let mut sharp = Vec::new();
        for tile in &tiles {
            let cell = Cell { tile: *tile, pixels };
            self.cells.want(cell, scale, &map, cx);
            sharp.extend(self.cells.get(cell).map(|image| (*tile, image)));
        }
        if sharp.len() == tiles.len() && self.flight.is_none() {
            return vec![(1., sharp)];
        }
        let is_sharp = |cell: &Cell| cell.pixels == pixels && tiles.contains(&cell.tile);
        let others = self.cells.all().into_iter().filter(|(cell, _)| !is_sharp(cell));
        let sharp = sharp.into_iter().map(|(tile, image)| (Cell { tile, pixels }, image));
        let fades = self.is_prepared && self.flight.is_some_and(|flight| flight.is_journey());
        let mut groups: Vec<(f32, Vec<Piece>)> = Vec::new();
        for (cell, image) in others.chain(sharp) {
            // Seen from far above, the streets of a single town would be a patch on the map.
            let level = f64::from(cell.tile.z) + (f64::from(cell.pixels) / 512. / f64::from(scale)).log2();
            let there = if fades { 1. - ((level - look.zoom - 0.9) / 0.7).clamp(0., 1.) as f32 } else { 1. };
            match groups.last_mut() {
                _ if there == 0. => {}
                Some((same, pieces)) if *same == there => pieces.push((cell.tile, image)),
                _ => groups.push((there, vec![(cell.tile, image)])),
            }
        }
        groups
    }

    /// The middle and the radius of every marker in the window. Whoever is at the same place stands next to the others.
    fn circles(&self, look: Look, place_of: fn(&Moving) -> World) -> Vec<(f32, f32, f32)> {
        let size = self.size.get();
        let frame = look.frame(size, 1.);
        let (mut circles, mut taken) = (Vec::new(), Vec::new());
        for moving in &self.markers {
            let radius = moving.marker.radius(size.0 < SMALL);
            let (x, y) = frame.place(place_of(moving));
            // A place does not move for anybody.
            let is_free = moving.marker.is_place();
            let x = if is_free { x } else { marker::beside(&taken, (x, y, radius)) };
            if !is_free {
                taken.push((x, y, radius));
            }
            circles.push((x, y - moving.marker.lift(), radius));
        }
        circles
    }

    /// What is written under them.
    fn tags(&self, circles: &[(f32, f32, f32)]) -> Vec<Tag> {
        let is_small = self.size.get().0 < SMALL;
        let people = self.markers.iter().filter(|moving| moving.marker.is_somebody()).count();
        let wanted = self.markers.iter().zip(circles).map(|(moving, circle)| {
            let name = match &moving.marker.looks {
                Looks::Person { words, .. } if !is_small || people > 1 => Some(words.clone()),
                Looks::Place { name, has_name: true, .. } => Some(name.clone()),
                _ => None,
            };
            Wanted { circle: *circle, name, must: moving.marker.is_somebody() }
        });
        marker::tags(&wanted.collect::<Vec<_>>())
    }

    /// Writes the names on the map around everything that lies on it.
    fn write_names(&mut self, look: Look, scale: f32, cx: &mut Context<Self>) {
        // Whoever is on their way gets there before the names do.
        let circles = self.circles(look, Moving::goal);
        let tags = self.tags(&circles);
        let taken = circles.into_iter().map(marker::room_of).chain(tags.iter().map(Tag::room)).collect();
        let (map, arrived) = (self.pieces.read(cx).map(), self.pieces.read(cx).arrived());
        let (letters, size) = (letters(cx), self.size.get());
        let naming = Naming { look, size, scale, map: &map, arrived, letters: &letters, taken };
        self.cells.name(naming, cx);
    }

    fn markers(&self, circles: &[(f32, f32, f32)], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let size = self.size.get();
        let mut drawn = Vec::new();
        for (moving, &(x, y, radius)) in self.markers.iter().zip(circles) {
            let marker = &moving.marker;
            if x < -60. || y < -60. || x > size.0 + 60. || y > size.1 + 60. {
                continue;
            }
            let (id, spot, is_still, leads) = (marker.id, marker.spot, self.is_still, marker.is_somebody());
            let words = match &marker.looks {
                Looks::Person { name, words, .. } => format!("{name}, {words}").into(),
                Looks::Home => SharedString::from("Home"),
                Looks::Place { name, .. } => name.clone(),
                Looks::Photos { count: 1, .. } => "1 photo".into(),
                Looks::Photos { count, .. } => format!("{count} photos").into(),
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
                .when(!is_still, |this| {
                    this.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if leads {
                                this.lead_to(id, cx);
                            }
                            cx.emit(MapEvent::Picked(id));
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(MapEvent::Asked { marker: Some(id), spot, sight: None, at: event.position });
                            }),
                        )
                });
            drawn.push(face.into_any_element());
        }
        for Tag { words, x, top } in self.tags(circles) {
            // Wider than any name, so that its middle is below the face.
            let label = div()
                .absolute()
                .left(px(x - 180.))
                .top(px(top))
                .w(px(360.))
                .flex()
                .justify_center()
                .child(marker::label(words, cx));
            drawn.push(label.into_any_element());
        }
        drawn
    }

    /// The card that is open, and the one before it for as long as it can still be seen.
    fn cards(&mut self, look: Look, circles: &[(f32, f32, f32)], window: &Window, cx: &App) -> Vec<AnyElement> {
        let mut cards = Vec::new();
        if let Some(last) = &self.last_card {
            match last.leaving.left(window, cx) {
                Some(left) => {
                    let (x, y) = look.frame(self.size.get(), 1.).place(last.marker.spot.on_map());
                    let radius = last.marker.radius(self.size.get().0 < SMALL);
                    let card = self.card_at((x, y - last.marker.lift(), radius), last.view.clone(), None);
                    cards.extend(card.map(|card| card.opacity(left).into_any_element()));
                }
                None => self.last_card = None,
            }
        }
        let is_near = !self.flight.is_some_and(|flight| flight.is_journey() && flight.passed() < NEARLY);
        if let Some((id, view)) = self.card.clone()
            && let Some(place) = self.markers.iter().position(|moving| moving.marker.id == id)
        {
            self.is_card_open |= is_near;
            if self.is_card_open {
                cards.extend(self.card_at(circles[place], view, Some(id)).map(IntoElement::into_any_element));
            }
        }
        cards
    }

    /// Above its marker, or below it where there is no room.
    /// With the id of a marker it comes out of it, once. Without one, nobody can click on it any more.
    fn card_at(&self, (x, y, radius): (f32, f32, f32), card: AnyView, opens: Option<Uuid>) -> Option<Div> {
        let (wide, high) = self.size.get();
        if x < 0. || y < -radius || x > wide || y > high + radius {
            return None;
        }
        let height = self.card_height.clone();
        let width = CARD.min(wide - 2. * EDGE);
        let over = y - radius - GAP;
        // The tip of a pin is there, or the name of a person.
        let under = y + radius + 26. + GAP;
        let has_room = over - self.card_height.get() >= EDGE || over >= high - under;
        let place = div()
            .absolute()
            .flex()
            .flex_col()
            .left(px((x - width / 2.).clamp(EDGE, (wide - width - EDGE).max(EDGE))))
            .map(|this| match has_room {
                true => this.bottom(px(high - over)).max_h(px((over - EDGE).max(0.))),
                false => this.top(px(under)).max_h(px((high - under - EDGE).max(0.))),
            })
            .w(px(width))
            .when(opens.is_some(), Div::occlude);
        let sheet = div()
            .id("map-card")
            .min_h_0()
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
        let measure = canvas(
            move |bounds, window, _| {
                let now = f32::from(bounds.size.height);
                if opens.is_some() && (height.replace(now) - now).abs() > 0.5 {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        );
        let inside = div().relative().child(card).child(measure.absolute().inset_0());
        let whole = div().min_h_0().flex().flex_col().child(raised(CARD_RADIUS)).child(sheet.child(inside));
        let from = if has_room { 10. } else { -10. };
        Some(match opens {
            Some(id) => place.child(whole.rise_for(OPENING, from, ("map-card", id.as_u128() as u64), 0)),
            None => place.child(whole.relative()),
        })
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let sheet = || div().flex().flex_col().rounded(px(18.)).overflow_hidden().on_glass(capsule(px(18.)));
        let button = |id: &'static str, icon: Icon, name: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.))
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
        let has_people = self.markers.iter().any(|moving| moving.marker.is_somebody());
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
                        button("all", Icon::Named("target"), "Show everyone")
                            .on_click(cx.listener(|this, _, _, cx| this.show_all(cx))),
                    ),
                )
            })
            .child(
                sheet()
                    .child(button("closer", Icon::Add, "Zoom in").on_click(step(1.)))
                    .child(div().h(px(1.)).bg(c.divider))
                    .child(button("further", Icon::Named("minus"), "Zoom out").on_click(step(-1.))),
            )
            .into_any_element()
    }

    /// Says why there is nothing to see yet. The hub fetches each part of the world only once.
    fn waits(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let words = match self.pieces.read(cx).is_stuck() {
            true => "Can't load the map right now. Retrying…",
            false => "Loading map…",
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
            .text_fine(&style)
            .text_color(style.colors.text_secondary)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| {
                cx.stop_propagation();
                cx.open_url("https://www.openstreetmap.org/copyright");
            })
            .child("© OpenStreetMap, Overture Maps")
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
        } else if self.is_shown() && self.grabbed.is_none() && self.look != self.told {
            self.told = self.look;
            cx.defer_in(window, |_, _, cx| cx.emit(MapEvent::Moved));
        }
        let style = cx.style();
        let ground = rgb(palette(style.dark).land());
        let mut pictures = Vec::new();
        let mut names = Vec::new();
        let mut markers = Vec::new();
        let mut under = Vec::new();
        let size_now = self.size.get();
        let look = self.look.filter(|_| self.is_shown());
        if let Some(look) = look {
            pictures = self.pictures(look, scale, cx);
            // On a journey those of the other place are written on the way.
            match self.flight {
                None => self.write_names(look, scale, cx),
                Some(flight) if flight.is_journey() && flight.passed() > 0.4 => {
                    self.write_names(flight.to.sharp(scale).filling(size_now, scale), scale, cx);
                }
                Some(_) => {}
            }
            names = self.cells.shown_names(cx);
            if self.flight.is_some_and(|flight| flight.is_journey()) {
                for (names, there) in &mut names {
                    let grown = (names.frame.zoom - look.zoom).abs() as f32;
                    *there *= 1. - ((grown - 0.3) / 0.6).clamp(0., 1.);
                }
            }
            let circles = self.circles(look, Moving::place);
            markers = self.markers(&circles, cx);
            markers.extend(self.cards(look, &circles, window, cx));
            let frame = look.frame(size_now, 1.);
            under = self
                .markers
                .iter()
                .zip(circles)
                .filter(|(moving, _)| moving.marker.is_somebody())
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
        let measure = canvas(
            move |bounds, _, cx| {
                let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if size_then.replace(now) != now {
                    // The first time nobody knows how large it is.
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            },
            move |bounds, (), window, _| {
                let corners = Corners::all(radius.unwrap_or_default());
                let flat = |color| quad(bounds, corners, color, px(0.), color, gpui_kit::BorderStyle::Solid);
                window.paint_quad(flat(gpui_kit::Hsla::from(ground)));
            },
        );
        let corners = Corners::all(radius.unwrap_or_default());
        let ground = pictures.into_iter().zip(std::iter::repeat(frame)).filter_map(|((there, pictures), frame)| {
            let frame = frame?;
            let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let at = whole_pixels(bounds.origin, scale);
                for (tile, image) in pictures {
                    let (from, to) = place(&frame, tile);
                    let square = Bounds::from_corners(at(from), at(to));
                    let _ = window.paint_image(bounds, square, corners, image, 0, false);
                }
            };
            Some(layer(there).child(canvas(|_, _, _| {}, paint).size_full()))
        });
        let names = names.into_iter().zip(std::iter::repeat(frame)).filter_map(|((names, there), frame)| {
            let frame = frame.filter(|_| there > 0.)?;
            let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let at = whole_pixels(bounds.origin, scale);
                let grown = (frame.zoom - names.frame.zoom).exp2() as f32;
                let corner = at(frame.place(names.frame.spot(0., 0.)));
                let (wide, high) = (names.frame.width * grown, names.frame.height * grown);
                let picture = names.image.size(0);
                let exact = if (grown - 1.).abs() < 1e-4 {
                    size(px(picture.width.0 as f32 / scale), px(picture.height.0 as f32 / scale))
                } else {
                    size(px(wide), px(high))
                };
                let _ = window.paint_image(bounds, Bounds::new(corner, exact), corners, names.image, 0, false);
            };
            Some(layer(there).child(canvas(|_, _, _| {}, paint).size_full()))
        });
        let (ground, names): (Vec<_>, Vec<_>) = (ground.collect(), names.collect());
        let under = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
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
        );

        let origin = Rc::new(Shared::new(Point::<Pixels>::default()));
        let is_grabbed = self.grabbed.is_some();
        let is_on_sight = self.is_on_sight;
        let (at_wheel, at_grab, at_drag) = (origin.clone(), origin.clone(), origin.clone());
        let (at_click, at_ask, at_paint) = (origin.clone(), origin.clone(), origin);
        div()
            .id("map")
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded(self.radius.unwrap_or_default())
            .child(canvas(move |bounds, _, _| at_paint.set(bounds.origin), |_, _, _, _| {}).absolute().inset_0())
            .child(takes_steps())
            .child(measure.absolute().inset_0())
            .children(ground)
            .children(names)
            .child(under.absolute().inset_0())
            .children(waits)
            .children(markers)
            .child(self.thanks(cx))
            .map(|this| match self.is_still {
                true => this.on_click(cx.listener(|_, _, _, cx| cx.emit(MapEvent::Opened))),
                false => this
                    .cursor(match (is_grabbed, is_on_sight) {
                        (true, _) => CursorStyle::ClosedHand,
                        (_, true) => CursorStyle::PointingHand,
                        _ => CursorStyle::OpenHand,
                    })
                    .on_scroll(cx.listener(move |this, event, window, cx| {
                        this.wheel(event, at_wheel.get(), window.scale_factor(), cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| {
                            this.grab(event, at_grab.get(), window.scale_factor(), cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.ask(event.position, at_ask.get(), cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event, _, cx| this.drag(event, at_drag.get(), cx)))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                            if this.grabbed.is_some() && !this.is_moved {
                                this.click(event.position - at_click.get(), cx);
                            }
                            this.let_go(cx);
                        }),
                    )
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
                    .child(self.buttons(cx)),
            })
    }
}

/// Something as large as the map, and how much there is of it.
fn layer(there: f32) -> Div {
    div().absolute().inset_0().opacity(there)
}

/// Points of the map in the window. Between pixels, pictures would be blurred.
fn whole_pixels(origin: Point<Pixels>, scale: f32) -> impl Fn((f32, f32)) -> Point<Pixels> {
    let snap = move |at: f32| px((at * scale).round() / scale);
    move |(x, y)| point(snap(f32::from(origin.x) + x), snap(f32::from(origin.y) + y))
}
