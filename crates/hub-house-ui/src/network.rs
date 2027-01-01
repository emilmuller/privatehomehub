//! The Thread network as a live picture: every device in it, which others pass its messages on, how good the connections
//! are, and whether the whole is healthy. The devices are only asked about it while somebody looks.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, CursorStyle, Div, DragMoveEvent, Empty, Entity, FontWeight, Hsla, LineCap,
    PathBuilder, PathStyle, Pixels, Point, Role, ScrollEvent, SharedString, StrokeOptions, Window, canvas, div, fill,
    point, px, size,
};
use hub_app::{Account, AskHub, Loaded, could_not_load, failure, keep, on_change_of, words};
use hub_client::protocol::house::{Device, NETWORK, ThreadKind, ThreadLink, ThreadNetwork, ThreadState};
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, PAGE_EDGE, Reachable, Scrolls, Style, StyledText, details_row, fold_arrow,
    motion::{self, Appears, Moving, mix},
    page_width, progress_ring, smooth, wide,
};
use hub_views::house::network::{
    Absent, CORNER, Contact, Finding, GLOW, Grade, Health, Line, Map, NAME, Node, Place, Point as At, Severity,
    Strength, Who, arrange, bend, health, reach, signal, strength, to_name,
};
use jiff::Timestamp;
use uuid::Uuid;
use web_time::Instant;

use crate::{page::show_details, signs, state::House};

pub const THREAD_NETWORK: &str = "Thread network";
/// The name of its icon.
pub const MESH: &str = "mesh";

/// What is said about the network, beside the picture or below it.
const ASIDE: f32 = 316.;
/// With less room, it is below.
const ROOM_BESIDE: f32 = 820.;
/// How high the picture is there.
const HIGH: f32 = 440.;
/// Everyone gets new places when the room has changed by more than this share. Until then, the lines only get a little longer.
const SAME_ROOM: f32 = 0.12;
/// From these sizes on, the names of routers and then of all others can be read.
const ROUTER_NAMES: f32 = 0.45;
const NAMES: f32 = 0.75;
const MOST_ZOOM: f32 = 4.;
/// For a message from one to the next.
const HOP: Duration = Duration::from_millis(420);
/// Between two messages that have come at the same time.
const AFTER: Duration = Duration::from_millis(160);
/// Nobody can follow more of them.
const MOST_DOTS: usize = 24;

/// Whether the home has a Thread network at all.
pub struct HasNetwork {
    network: Loaded<ThreadNetwork>,
    /// How many devices there were the last time it was asked. A new one can bring the network with it.
    devices: usize,
}

impl HasNetwork {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let peek = |session: hub_client::Session| async move { session.peek_at_thread_network().await };
            let fetch = Rc::new(Loaded::fetcher(|this: &mut Self| &mut this.network, peek));
            fetch(cx);
            // It also comes when the smart home is there again.
            let again = fetch.clone();
            on_change_of(cx, vec![NETWORK.into()], move |_, cx| again(cx));
            let house = House::of(cx);
            cx.observe(&house, move |this, house, cx| {
                let devices = house.read(cx).devices().map_or(this.devices, |devices| devices.len());
                if std::mem::replace(&mut this.devices, devices) != devices {
                    fetch(cx);
                }
            })
            .detach();
            Self { network: Loaded::Loading, devices: 0 }
        })
    }

    /// An older hub or smart home doesn't know of it.
    pub fn is_there(&self) -> bool {
        self.network.ready().is_some_and(|network| network.state != ThreadState::None)
    }

    /// Whether a device is in it, or would be if it weren't offline.
    pub fn has(&self, device: &Device) -> bool {
        let network = self.network.ready().filter(|_| device.is_direct());
        network.is_some_and(|network| network.devices.iter().any(|one| device.details.inside == Some(one.device)))
    }
}

/// What somebody looks at.
#[derive(Debug, Clone, PartialEq)]
enum Chosen {
    /// It may get another place in the list while somebody looks at it.
    Node(Box<Node>),
    /// By its title, which is what stays the same about it.
    Finding(String),
}

/// A message on its way, which has been sent or has come.
struct Dot {
    /// The short addresses from the device to the hub.
    way: Vec<u16>,
    is_sent: bool,
    begun: Instant,
}

pub struct NetworkPage {
    network: Loaded<ThreadNetwork>,
    is_asking: bool,
    /// There is something new, and nobody has looked at it yet.
    is_old: bool,
    /// The last time it was asked, no answer came.
    has_failed: bool,
    map: Rc<Map>,
    health: Health,
    arranged: Option<Arranged>,
    /// Where everyone was before, and how they come to their new places.
    from: Vec<At>,
    goes: Moving,
    chosen: Option<Chosen>,
    /// The device that somebody wants to see as soon as it is in the picture.
    wanted: Option<Uuid>,
    /// The one under the pointer.
    over: Option<u16>,
    dots: Rc<RefCell<Vec<Dot>>>,
    room: Rc<Cell<Bounds<Pixels>>>,
    /// How much larger than all of it, and how far away from its middle.
    zoom: f32,
    moved: Point<Pixels>,
    held: Rc<Cell<Option<Held>>>,
}

/// Where the pointer took hold of the picture, and how far that was from its middle.
type Held = (Point<Pixels>, Point<Pixels>);

/// Where everyone belongs, for a network and the room that there was.
struct Arranged {
    map: Rc<Map>,
    room: [f32; 2],
    places: Vec<Place>,
    /// Less than 1 if there is no room for all names.
    size: f32,
    /// Where they were the last time they were drawn, from the middle of the room.
    drawn: Vec<At>,
}

impl Arranged {
    fn is_for(&self, map: &Map, room: [f32; 2]) -> bool {
        let way = |map: &Map, node: &Node| node.next.as_ref().map(|(next, _)| map.nodes[*next].address);
        let is_same = |(before, now): (&Node, &Node)| {
            before.is_same(now)
                && before.name == now.name
                && before.kind == now.kind
                && way(&self.map, before) == way(map, now)
        };
        (0..2).all(|axis| (room[axis] / self.room[axis] - 1.).abs() < SAME_ROOM)
            && self.map.nodes.len() == map.nodes.len()
            && self.map.nodes.iter().zip(&map.nodes).all(is_same)
    }
}

/// Which of them somebody wants to see. All others step back.
#[derive(Clone, Default, PartialEq)]
struct Lit {
    nodes: HashSet<usize>,
    /// By both of their ends.
    lines: HashSet<[usize; 2]>,
}

struct Drags;

impl Render for Drags {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl NetworkPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Only what is seen asks again, because that is what keeps the devices busy.
        on_change_of(cx, vec![NETWORK.into()], |this: &mut Self, cx| {
            this.is_old = true;
            cx.notify();
        });
        let house = House::of(cx);
        cx.observe(&house, |this, _, cx| {
            this.is_old |= this.has_failed;
            this.understand(cx);
            cx.notify();
        })
        .detach();
        Self {
            network: Loaded::Loading,
            is_asking: false,
            is_old: true,
            has_failed: false,
            map: Rc::default(),
            health: Health { grade: None, findings: Vec::new() },
            arranged: None,
            from: Vec::new(),
            goes: Moving::at_rest(1.),
            chosen: None,
            wanted: None,
            over: None,
            dots: Rc::default(),
            room: Rc::default(),
            zoom: 1.,
            moved: Point::default(),
            held: Rc::default(),
        }
    }

    /// Such as `MyHome · Channel 15`.
    pub fn about(&self) -> String {
        let Some(network) = self.network.ready().filter(|network| !network.name.is_empty()) else {
            return String::new();
        };
        format!("{} · Channel {}", network.name, network.channel)
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.is_asking {
            return;
        }
        (self.is_asking, self.is_old) = (true, false);
        let session = Account::session(cx);
        cx.ask(async move { session.thread_network().await }, |this, answer, cx| {
            this.is_asking = false;
            this.has_failed = answer.is_err();
            match answer {
                Ok(network) => {
                    let before = std::mem::replace(&mut this.network, Loaded::Ready(network));
                    this.understand(cx);
                    if let Loaded::Ready(before) = before {
                        this.messages_since(&before, cx);
                    }
                }
                Err(error) if this.network.ready().is_none() => this.network = Loaded::Failed(failure(&error, cx)),
                Err(_) => {}
            }
            cx.notify();
        })
        .detach();
    }

    /// Makes a picture of what the hub has said.
    fn understand(&mut self, cx: &mut Context<Self>) {
        let Some(network) = self.network.ready() else { return };
        let devices = House::of(cx).read(cx).devices().unwrap_or_default();
        let map = Map::new(network, &devices);
        self.health = health(network, &map, Timestamp::now());
        if let Some(Chosen::Node(chosen)) = &mut self.chosen {
            // With what is new about it. Whoever has left the network isn't looked at any more.
            match map.nodes.iter().find(|node| node.is_same(chosen)) {
                Some(node) => **chosen = node.clone(),
                None => self.chosen = None,
            }
        }
        self.map = Rc::new(map);
        if let Some(place) = self.wanted.and_then(|wanted| self.map.place_of(wanted)) {
            self.wanted = None;
            self.chosen = Some(Chosen::Node(Box::new(self.map.nodes[place].clone())));
        }
    }

    /// Shows a device in the picture.
    pub fn show(&mut self, device: Uuid, cx: &mut Context<Self>) {
        self.wanted = Some(device);
        self.understand(cx);
        cx.notify();
    }

    /// Gives everyone a place in this room. Those who are in another place now go there from where they are.
    fn arrange(&mut self, room: [f32; 2]) {
        if self.arranged.as_ref().is_some_and(|arranged| arranged.is_for(&self.map, room)) {
            return;
        }
        let place_before = |node: &Node| {
            let before = self.arranged.as_ref()?;
            let place = before.map.nodes.iter().position(|one| one.is_same(node))?;
            before.drawn.get(place).copied()
        };
        let before: Vec<Option<At>> = self.map.nodes.iter().map(place_before).collect();
        let (places, size) = arrange(&self.map, room, &before);
        let from = self.map.nodes.iter().enumerate().map(|(one, node)| {
            // Whoever is new comes out of the one that it depends on.
            let beside = || node.next.as_ref().and_then(|(next, _)| before[*next]);
            before[one].or_else(beside).unwrap_or(places[one].at)
        });
        self.from = from.collect();
        self.goes = Moving::begins(motion::USUAL);
        self.arranged = Some(Arranged { map: self.map.clone(), room, places, size, drawn: self.from.clone() });
    }

    /// Lets people see the messages that have gone through the network since then.
    fn messages_since(&mut self, before: &ThreadNetwork, cx: &App) {
        let Some(network) = self.network.ready().filter(|_| !cx.reduce_motion()) else { return };
        let mut dots = self.dots.borrow_mut();
        for device in &network.devices {
            let was = before.devices.iter().find(|one| one.device == device.device);
            let place = self.map.nodes.iter().position(|node| Some(node.address) == device.address);
            let (Some(was), Some(place)) = (was, place) else { continue };
            let way: Vec<u16> = self.map.way(place).into_iter().map(|one| self.map.nodes[one].address).collect();
            for (is_sent, new) in [(true, device.sent > was.sent), (false, device.heard > was.heard)] {
                if new && way.len() > 1 && dots.len() < MOST_DOTS {
                    // An answer comes after its question.
                    let begun =
                        Instant::now() + AFTER * (dots.len() % 5) as u32 + if is_sent { Duration::ZERO } else { HOP };
                    dots.push(Dot { way: way.clone(), is_sent, begun });
                }
            }
        }
    }

    /// Where everyone is right now, from the upper left of the room, and how large they are.
    fn places(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(Vec<Place>, f32)> {
        let room = self.room.get().size;
        let sides = [room.width.as_f32(), room.height.as_f32()];
        if sides.iter().any(|side| *side < 1.) {
            return None;
        }
        self.arrange(sides);
        let share = self.goes.at(window, cx);
        let arranged = self.arranged.as_mut()?;
        let grown = [0, 1].map(|axis| sides[axis] / arranged.room[axis]);
        let now = self.from.iter().zip(&arranged.places);
        arranged.drawn =
            now.map(|(from, to)| [0, 1].map(|axis| mix(from[axis], to.at[axis], share) * grown[axis])).collect();
        let middle = [sides[0] / 2. + self.moved.x.as_f32(), sides[1] / 2. + self.moved.y.as_f32()];
        let places = arranged
            .drawn
            .iter()
            .zip(&arranged.places)
            .map(|(at, place)| Place { at: [0, 1].map(|axis| middle[axis] + at[axis] * self.zoom), ..*place });
        Some((places.collect(), (arranged.size * self.zoom).clamp(0.4, 1.12)))
    }

    /// The one that somebody has chosen, or that they point at.
    fn looked_at(&self) -> Option<usize> {
        let over = self.over.and_then(|over| self.map.nodes.iter().position(|node| node.address == over));
        over.or_else(|| match self.chosen.as_ref()? {
            Chosen::Node(chosen) => self.map.nodes.iter().position(|node| node.is_same(chosen)),
            Chosen::Finding(_) => None,
        })
    }

    fn lit(&self) -> Option<Lit> {
        let mut lit = Lit::default();
        let map = &self.map;
        let line = |one: usize, other: usize| [one.min(other), one.max(other)];
        let add_way = |from: usize, lit: &mut Lit| {
            let way = map.way(from);
            lit.lines.extend(way.windows(2).map(|ends| line(ends[0], ends[1])));
            lit.nodes.extend(way);
        };
        if let Some(one) = self.looked_at() {
            if map.nodes[one].is_hub() {
                return None;
            }
            add_way(one, &mut lit);
            for (other, _) in map.lines_of(one) {
                lit.nodes.insert(other);
                lit.lines.insert(line(one, other));
            }
            return Some(lit);
        }
        let Some(Chosen::Finding(title)) = &self.chosen else { return None };
        let finding = self.health.findings.iter().find(|one| one.title == *title)?;
        for (one, _) in &finding.nodes {
            lit.nodes.insert(*one);
            if finding.severity == Severity::Tip {
                map.behind(*one).into_iter().for_each(|behind| add_way(behind, &mut lit));
            } else if let Some((next, _)) = &map.nodes[*one].next {
                lit.nodes.insert(*next);
                lit.lines.insert(line(*one, *next));
            }
        }
        (!lit.nodes.is_empty()).then_some(lit)
    }

    fn choose(&mut self, chosen: Option<Chosen>, cx: &mut Context<Self>) {
        self.wanted = None;
        self.chosen = if self.chosen == chosen { None } else { chosen };
        cx.notify();
    }

    fn choose_node(&mut self, place: usize, cx: &mut Context<Self>) {
        let node = self.map.nodes.get(place).cloned();
        self.choose(node.map(|node| Chosen::Node(Box::new(node))), cx);
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let by = event.delta.pixel_delta(px(20.));
        if !event.modifiers.secondary(cx) {
            // The page scrolls, if it can.
            return;
        }
        cx.stop_propagation();
        let zoom = (self.zoom * (by.y.as_f32() / 200.).clamp(-1., 1.).exp()).clamp(1., MOST_ZOOM);
        // What is under the pointer stays there.
        let from_middle = event.position - self.room.get().center();
        let share = zoom / self.zoom;
        self.moved = from_middle - (from_middle - self.moved) * share;
        self.zoom = zoom;
        self.stay_in_view();
        cx.notify();
    }

    /// Nobody can lose the picture.
    fn stay_in_view(&mut self) {
        let most = self.room.get().size.map(|side| side * ((self.zoom - 1.) / 2.));
        self.moved.x = self.moved.x.clamp(-most.width, most.width);
        self.moved.y = self.moved.y.clamp(-most.height, most.height);
    }

    fn on_drag(&mut self, event: &DragMoveEvent<Drags>, _: &mut Window, cx: &mut Context<Self>) {
        let at = event.event.position;
        let (from, moved) = self.held.get().unwrap_or((at, self.moved));
        self.held.set(Some((from, moved)));
        self.moved = moved + (at - from);
        self.stay_in_view();
        cx.notify();
    }

    /// Everyone and the lines between them.
    fn picture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let lit = self.lit();
        let dims = motion::follow("dims", f32::from(u8::from(lit.is_some())), motion::MAKES_WAY, window, cx);
        let (measured, view) = (self.room.clone(), cx.entity());
        let measure = canvas(
            move |bounds, _, cx| {
                if measured.replace(bounds).size != bounds.size {
                    cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        );
        let mut whole = div()
            .id("thread-network")
            .role(Role::Group)
            .aria_label(format!(
                "Picture of the Thread network with {}",
                words::many(self.map.nodes.len(), "device", "devices")
            ))
            .relative()
            .size_full()
            .overflow_hidden()
            .on_scroll(cx.listener(Self::on_scroll))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.chosen.take().is_some() {
                    cx.notify();
                }
            }))
            .child(measure.absolute().inset_0());
        if self.zoom > 1. {
            let held = self.held.clone();
            whole = whole
                .cursor(CursorStyle::OpenHand)
                .on_drag(Drags, move |_, _, _, cx| {
                    held.set(None);
                    cx.new(|_| Empty)
                })
                .on_drag_move(cx.listener(Self::on_drag));
        }
        let Some((places, size)) = self.places(window, cx) else { return whole.into_any_element() };
        let at: Vec<Point<Pixels>> = places.iter().map(|place| point(px(place.at[0]), px(place.at[1]))).collect();
        let lines = self.lines(&places, size, lit.as_ref(), dims, &style);
        let dots = self.dots.clone();
        if !dots.borrow().is_empty() {
            dots.borrow_mut().retain(|dot| !dot.is_there());
            window.request_animation_frame();
        }
        let (addresses, color) =
            (self.map.nodes.iter().map(|node| node.address).collect::<Vec<_>>(), style.colors.accent);
        let ends = at.clone();
        let drawn = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                lines.iter().for_each(|line| line.paint(bounds.origin, window));
                let place = |address: &u16| {
                    addresses.iter().position(|one| one == address).map(|one| bounds.origin + ends[one])
                };
                dots.borrow().iter().for_each(|dot| dot.paint(&place, color, window));
            },
        );
        let nodes = (0..places.len()).map(|one| self.node(one, places[one], size, lit.as_ref(), dims, cx));
        let nodes: Vec<_> = nodes.collect();
        let reset = (self.zoom > 1.).then(|| {
            let all = Button::icon_only("whole", Icon::Named("fullscreen-exit"), "Show the whole network");
            let all = all.on_click(cx.listener(|this, _, _, cx| {
                (this.zoom, this.moved) = (1., Point::default());
                cx.notify();
            }));
            div().absolute().bottom(px(8.)).right(px(8.)).child(all)
        });
        whole.child(drawn.absolute().inset_0()).children(nodes).children(reset).into_any_element()
    }

    fn lines(&self, places: &[Place], size: f32, lit: Option<&Lit>, dims: f32, style: &Style) -> Vec<Stroke> {
        let c = &style.colors;
        let stroke = |line: &Line| {
            let [one, other] = line.ends;
            let is_lit = lit.is_some_and(|lit| lit.lines.contains(&line.ends));
            let strength = strength(&line.link);
            // Other ways are only there to be seen. Whoever looks at one of the two wants to know more about them.
            let (color, width) = match (line.is_way, is_lit) {
                (true, _) => (tint(strength, style), thickness(strength)),
                (false, true) => (tint(strength, style), 1.5),
                (false, false) => (c.text_tertiary.opacity(0.4), 1.),
            };
            let fades = if is_lit { 1. } else { mix(1., if line.is_way { 0.25 } else { 0.4 }, dims) };
            let [from, to] = [one, other].map(|end| places[end].at);
            let over = (!line.is_way).then(|| bend(from, to, places[0].at));
            // Lines end at the edges, so that nothing shines through those who step back.
            let ends_at = |end: usize, from: At, to: At| {
                let (x, y) = (to[0] - from[0], to[1] - from[1]);
                let share = reach(&self.map.nodes[end]) * size / x.hypot(y).max(1.);
                point(px(from[0] + x * share), px(from[1] + y * share))
            };
            Stroke {
                from: ends_at(one, from, over.unwrap_or(to)),
                to: ends_at(other, to, over.unwrap_or(from)),
                bend: over.map(|over| point(px(over[0]), px(over[1]))),
                width,
                color: color.opacity(fades),
                is_dashed: (line.is_way || is_lit) && !matches!(strength, Some(Strength::Strong | Strength::Medium)),
            }
        };
        let mut all: Vec<(bool, Stroke)> = self.map.lines.iter().map(|line| (line.is_way, stroke(line))).collect();
        // The ways are above all others.
        all.sort_by_key(|(is_way, _)| *is_way);
        all.into_iter().map(|(_, stroke)| stroke).collect()
    }

    fn node(
        &self,
        one: usize,
        place: Place,
        size: f32,
        lit: Option<&Lit>,
        dims: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let node = &self.map.nodes[one];
        let is_lit = lit.is_none_or(|lit| lit.nodes.contains(&one));
        let is_looked_at = self.looked_at() == Some(one);
        let disc = face(node, size, is_looked_at, self.trouble(one), cx);
        let is_large = size >= if node.is_router() { ROUTER_NAMES } else { NAMES };
        let has_name = is_large || node.is_hub() || is_looked_at || (lit.is_some() && is_lit);
        let is_gone = node.own().is_some_and(|own| own.contact != Contact::Connected);
        let away = px(to_name(node, size));
        let (width, high) = (px(NAME[0]), px(NAME[1]));
        let name = has_name.then(|| {
            let [across, along] = place.name;
            let beside = if along == 0 { away } else { px(CORNER - 4.) };
            div()
                .absolute()
                .w(width)
                .flex()
                .map(|this| match along {
                    0 => this.top(-high / 2.).h(high).items_center(),
                    1 => this.top(away),
                    _ => this.bottom(away),
                })
                .map(|this| match across {
                    0 => this.left(-width / 2.).justify_center().text_center(),
                    1 => this.left(beside).justify_start(),
                    _ => this.right(beside).justify_end().text_right(),
                })
                .child(
                    div()
                        .max_w_full()
                        .px(px(4.))
                        .rounded(px(5.))
                        // So that it can be read if a line goes through it.
                        .when(place.is_crossed, |this| this.bg(c.pane))
                        .line_clamp(2)
                        .text_ellipsis()
                        .text_caption(&style)
                        .text_color(if is_gone { c.text_tertiary } else { c.text })
                        .when(node.is_hub() || is_looked_at, |this| this.font_weight(FontWeight::SEMIBOLD))
                        .child(node.name.clone()),
                )
        });
        let address = node.address;
        let key = node.radio.clone().unwrap_or_else(|| format!("{address:04x}"));
        let size = px(reach(node) * size);
        let body = div()
            .id(SharedString::from(format!("node {key}")))
            .as_button(format!("{}. {}", node.name, what(node)), cx)
            .absolute()
            .left(-size)
            .top(-size)
            .size(size * 2.)
            .rounded_full()
            .cursor_pointer()
            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                let before = this.over;
                match is_over {
                    true => this.over = Some(address),
                    false if this.over == Some(address) => this.over = None,
                    false => {}
                }
                if this.over != before {
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.choose_node(one, cx);
            }))
            .child(disc);
        div()
            .absolute()
            .left(px(place.at[0]))
            .top(px(place.at[1]))
            .opacity(if is_lit { 1. } else { mix(1., 0.3, dims) })
            .child(body)
            .children(name)
            .appears(SharedString::from(format!("node {key} comes")))
            .into_any_element()
    }

    /// Whether something is wrong with this one.
    fn trouble(&self, one: usize) -> bool {
        let problems = self.health.findings.iter().filter(|finding| finding.severity >= Severity::Problem);
        problems.flat_map(|finding| &finding.nodes).any(|(node, _)| *node == one)
    }

    /// What there is to say about all of it.
    fn overview(&self, network: &ThreadNetwork, cx: &mut Context<Self>) -> Div {
        // Whoever has just gone offline is one of the findings.
        let is_told = |one: &usize| self.health.findings.iter().any(|finding| finding.absent.contains(one));
        let absent: Vec<usize> = (0..self.map.absent.len()).filter(|one| !is_told(one)).collect();
        let absent = (!absent.is_empty()).then(|| {
            let style = cx.style();
            let rows: Vec<AnyElement> = absent.into_iter().map(|one| self.absent(one, cx)).collect();
            Card::new().children([div().text_strong(&style).child("Other Thread devices")]).children([div()
                .mx(px(-8.))
                .my(px(-4.))
                .flex()
                .flex_col()
                .children(rows)])
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(self.health_card(network, cx))
            .children(absent)
            .child(explanation(cx))
    }

    fn health_card(&self, network: &ThreadNetwork, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let c = &style.colors;
        let connected = network.devices.iter().filter(|device| device.is_connected).count();
        let routers = self.map.nodes.iter().filter(|node| node.is_router() && !node.is_hub()).count();
        let about = match self.health.grade {
            Some(_) => format!(
                "{connected} of {} connected · {}",
                words::many(network.devices.len(), "device", "devices"),
                words::many(routers, "router", "routers")
            ),
            None => {
                let answered = network.members.iter().filter(|member| !member.is_hub && !member.links.is_empty());
                let answered = answered.filter(|member| member.kind == ThreadKind::Router).count();
                format!("Asking each router which devices it can hear. {answered} of {routers} have answered.")
            }
        };
        let (front, grade) = match self.health.grade {
            Some(grade) => {
                let (icon, color) = match grade {
                    Grade::Good => (Icon::Check, c.added),
                    Grade::Fair => (Icon::Warning, c.waiting),
                    Grade::Poor => (Icon::Warning, c.critical),
                };
                let sign = div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(40.))
                    .rounded_full()
                    .bg(color.opacity(0.16))
                    .child(icon.size(px(20.)).plain().text_color(color));
                (sign.into_any_element(), grade.words())
            }
            None => {
                let ring = progress_ring("checking", px(24.), cx);
                let ring = div().size(px(40.)).flex().items_center().justify_center().child(ring);
                (ring.into_any_element(), "Checking")
            }
        };
        let heading = div().flex().items_center().gap(px(12.)).child(div().flex_none().child(front)).child(
            div()
                .min_w_0()
                .child(div().text_caption(&style).child("Network health"))
                .child(div().text_subtitle(&style).child(grade)),
        );
        let findings: Vec<AnyElement> =
            self.health.findings.iter().enumerate().map(|(index, one)| self.finding(index, one, cx)).collect();
        let is_fine = self.health.grade == Some(Grade::Good) && findings.is_empty();
        let fine = is_fine.then(|| {
            div()
                .text_body(&style)
                .text_color(c.text_secondary)
                .child("Every device has a good connection, and the network has more than one route where it needs it.")
        });
        let helps = self.health.grade.is_some_and(|grade| grade != Grade::Good).then(|| {
            let ask = |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                hub_chat_ui::ask(
                    "Check the health of our Thread network and tell me what to improve first.".into(),
                    cx,
                );
            };
            let ask = Button::new("improve", "Improve with AI").icon(Icon::Assistant).kind(Kind::Subtle).on_click(ask);
            div().mx(px(-14.)).flex().child(ask)
        });
        let list = (!findings.is_empty()).then(|| div().mx(px(-8.)).flex().flex_col().gap(px(2.)).children(findings));
        Card::new()
            .children([heading.child(div()).into_any_element()])
            .children([div().text_caption(&style).child(about).into_any_element()])
            .children(list)
            .children(fine)
            .children(helps)
    }

    /// One thing to know. The picture shows whom it is about when somebody clicks on it.
    fn finding(&self, index: usize, finding: &Finding, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_open = self.chosen == Some(Chosen::Finding(finding.title.clone()));
        let is_problem = finding.severity >= Severity::Problem;
        let color = match finding.severity {
            Severity::Tip => c.text_secondary,
            Severity::Problem => c.waiting_text,
            Severity::Outage => c.critical,
        };
        let has_more = !finding.nodes.is_empty() || !finding.absent.is_empty() || !is_problem;
        let title = finding.title.clone();
        let text = (is_problem || is_open)
            .then(|| div().text_caption(&style).text_color(c.text_secondary).child(finding.text.clone()));
        let about = finding.nodes.iter().map(|(node, says)| {
            let (node, name) = (*node, self.map.nodes[*node].name.clone());
            div()
                .id(SharedString::from(format!("finding {index} node {node}")))
                .as_button(name.clone(), cx)
                .px(px(8.))
                .py(px(5.))
                .rounded(px(7.))
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.choose_node(node, cx);
                }))
                .child(div().text_caption(&style).text_color(c.text).child(name))
                .child(div().text_caption(&style).child(says.clone()))
                .into_any_element()
        });
        let mut about: Vec<AnyElement> = if is_open { about.collect() } else { Vec::new() };
        if is_open {
            about.extend(finding.absent.iter().map(|one| self.absent(*one, cx)));
        }
        let about = (!about.is_empty()).then(|| div().mx(px(-8.)).pt(px(4.)).flex().flex_col().children(about));
        let row = div()
            .id(("finding", index))
            .flex()
            .gap(px(10.))
            .px(px(8.))
            .py(px(7.))
            .rounded(px(9.))
            .when(is_open, |this| this.bg(c.subtle_hover))
            .child(signs::named(finding.icon).size(px(16.)).mt(px(2.)).plain().text_color(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_strong(&style).child(finding.title.clone()))
                    .children(text)
                    .child(smooth(("finding more", index)).children(about)),
            );
        if !has_more {
            return row.into_any_element();
        }
        row.child(div().flex_none().mt(px(2.)).child(fold_arrow(is_open, px(14.), cx)))
            .hover(|this| this.bg(c.subtle_hover))
            .as_button(finding.title.clone(), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.choose(Some(Chosen::Finding(title.clone())), cx)))
            .into_any_element()
    }

    /// A device of this home with Thread that isn't in the picture.
    fn absent(&self, place: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let one: &Absent = &self.map.absent[place];
        let how = match one.own.contact {
            Contact::Connected => "Connected, location unknown".to_owned(),
            Contact::Connecting => "Connecting".to_owned(),
            Contact::Offline(Some(since)) => format!("Offline since {}", words::since(since)),
            Contact::Offline(None) => "Offline".to_owned(),
        };
        let device = one.own.id.and_then(|id| House::of(cx).read(cx).device(id));
        let icon = device.as_ref().map_or(Icon::Chip, signs::icon);
        let about: Vec<String> = one.room.iter().cloned().chain([how]).collect();
        let row = div()
            .id(("absent", place))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(9.))
            .child(icon.size(px(16.)).plain().text_color(c.text_tertiary))
            .child(
                div()
                    .min_w_0()
                    .child(div().truncate().text_body(&style).child(one.name.clone()))
                    .child(div().truncate().text_caption(&style).child(about.join(" · "))),
            );
        let Some(device) = device else { return row.into_any_element() };
        row.hover(|this| this.bg(c.subtle_hover))
            .as_button(one.name.clone(), cx)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                show_details(&device, cx);
            })
            .into_any_element()
    }

    /// Everything about one of them.
    fn about_node(&self, one: usize, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let (map, node) = (&self.map, &self.map.nodes[one]);
        let close = Button::icon_only("close-node", Icon::Close, "Close")
            .kind(Kind::Subtle)
            .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx)));
        let room = node.room.clone().map(|room| div().truncate().text_caption(&style).child(room));
        let heading = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_none().child(face(node, 22. / reach(node), false, false, cx)))
            .child(div().flex_1().min_w_0().child(div().text_subtitle(&style).child(node.name.clone())).children(room))
            .child(close);
        let role = div().text_body(&style).text_color(c.text_secondary).child(explains(map, one));
        let device = node.own().and_then(|own| own.id).and_then(|id| House::of(cx).read(cx).device(id));
        let open = device.map(|device| {
            let open = Button::new("device-page", "Show device").icon(Icon::Info).kind(Kind::Subtle);
            div().mx(px(-14.)).flex().child(open.on_click(move |_, _, cx| show_details(&device, cx)))
        });
        let first = Card::new().children([heading, role]).children(open);
        let way = (!node.is_hub()).then(|| self.way(one, cx));
        let others = self.others(one, cx);
        let mut facts: Vec<(&str, String)> = Vec::new();
        if let Some(own) = node.own() {
            let status = match own.contact {
                Contact::Connected => "Connected",
                Contact::Connecting => "Connecting",
                Contact::Offline(_) => "Not responding",
            };
            facts.push(("Status", status.into()));
            facts.push(("Messages", format!("{} sent, {} received", words::count(own.sent), words::count(own.heard))));
            let drops = match own.drops {
                0 => "None".to_owned(),
                drops => words::many(drops as usize, "time", "times"),
            };
            facts.push(("Lost connections", format!("{drops} in the last 24 hours")));
        }
        let member = self.network.ready().and_then(|network| {
            network.members.iter().find(|member| member.address == node.address && node.who == Who::Unknown)
        });
        facts.extend(member.and_then(|member| member.maker.clone()).map(|maker| ("Manufacturer", maker)));
        facts.extend(node.radio.clone().map(|radio| ("Extended address", radio.to_uppercase())));
        facts.push(("RLOC16", format!("0x{:04X}", node.address)));
        let facts = facts.into_iter().map(|(name, value)| details_row(name, value, &style));
        let facts = Card::new().children([div().text_strong(&style).child("Details")]).children([div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(facts)]);
        div().flex().flex_col().gap(px(14.)).child(first).children(way).children(others).child(facts)
    }

    /// From the device to the hub, one below the other.
    fn way(&self, one: usize, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let c = &style.colors;
        let map = &self.map;
        let way = map.way(one);
        let steps = way.iter().enumerate().map(|(index, place)| {
            let node = &map.nodes[*place];
            let is_last = index + 1 == way.len();
            let link = node.next.as_ref().filter(|_| !is_last).map(|(_, link)| link);
            let line = link.map(|link| {
                let color = tint(strength(link), &style);
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(28.))
                            .flex()
                            .justify_center()
                            .child(div().w(px(2.5)).h(px(26.)).rounded_full().bg(color)),
                    )
                    .child(div().min_w_0().truncate().text_caption(&style).child(how_good(link)))
            });
            let place = *place;
            let name = div()
                .id(("way", index))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_none().child(face(node, 14. / reach(node), false, false, cx)))
                .child(div().min_w_0().truncate().text_body(&style).child(node.name.clone()));
            let name = match index {
                0 => name.into_any_element(),
                _ => name
                    .hover(|this| this.text_color(c.accent_text))
                    .as_button(node.name.clone(), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_node(place, cx)))
                    .into_any_element(),
            };
            div().flex().flex_col().gap(px(3.)).child(name).children(line)
        });
        let steps: Vec<_> = steps.collect();
        let title = if way.len() == 1 { "Route unknown" } else { "Route to your hub" };
        Card::new().children([div().text_strong(&style).child(title)]).children([div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .children(steps)])
    }

    /// Who depends on it, and whom it hears besides that.
    fn others(&self, one: usize, cx: &mut Context<Self>) -> Option<Card> {
        let style = cx.style();
        let c = &style.colors;
        let map = &self.map;
        let on_way = map.nodes[one].next.as_ref().map(|(next, _)| *next);
        let lines = map.lines_of(one).into_iter().filter(|(other, _)| Some(*other) != on_way);
        let rows = lines.map(|(other, line)| {
            let node = &map.nodes[other];
            let color = tint(strength(&line.link), &style);
            div()
                .id(("other", other))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(9.))
                .hover(|this| this.bg(c.subtle_hover))
                .as_button(node.name.clone(), cx)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_node(other, cx)))
                .child(div().flex_none().size(px(8.)).rounded_full().bg(color))
                .child(div().flex_1().min_w_0().truncate().text_body(&style).child(node.name.clone()))
                .child(div().flex_none().text_caption(&style).child(how_good(&line.link)))
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| {
            Card::new().children([div().text_strong(&style).child("Other connections")]).children([div()
                .mx(px(-8.))
                .my(px(-4.))
                .flex()
                .flex_col()
                .children(rows)])
        })
    }
}

/// Such as `Strong, −62 dBm`.
fn how_good(link: &ThreadLink) -> String {
    let strength = strength(link).map_or("Signal unknown", Strength::words).to_owned();
    let signal = link.signal.map(signal);
    let lost = link.lost.filter(|lost| *lost > 0).map(|lost| format!("{lost}% lost"));
    [Some(strength), signal, lost].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// What somebody does in the network, in a few words.
fn what(node: &Node) -> &'static str {
    match (&node.who, node.kind) {
        (Who::Hub, _) => "Hub",
        (_, ThreadKind::Router) if node.is_border_router => "Border router",
        (_, ThreadKind::Router) => "Router",
        (_, ThreadKind::Sleeping) => "Battery device",
        (_, ThreadKind::Awake) => "End device",
    }
}

/// The same in full, for whoever wants to understand it.
fn explains(map: &Map, one: usize) -> String {
    let node = &map.nodes[one];
    let router = node.next.as_ref().map(|(next, _)| map.nodes[*next].name.as_str()).unwrap_or("a router");
    let router = if router == "Your hub" { "your hub" } else { router };
    let capital = hub_app::words::capital(router);
    let mut says = match (&node.who, node.kind) {
        (Who::Hub, ThreadKind::Router) => {
            "Your hub is a router in this network through its Thread antenna. All routes lead here.".to_owned()
        }
        (Who::Hub, _) => {
            format!("Your hub is in this network through its Thread antenna, and connects through {router}.")
        }
        (_, ThreadKind::Router) => {
            "This is a router. It's always on and passes messages on for other devices.".to_owned()
        }
        (_, ThreadKind::Sleeping) => format!(
            "This device saves its battery by turning its radio off most of the time. {capital} keeps messages for it until then."
        ),
        (_, ThreadKind::Awake) => {
            format!("This device is always on, but doesn't pass messages on. It connects through {router}.")
        }
    };
    if node.is_border_router && !node.is_hub() {
        says.push_str(" It's also a border router, which connects Thread with your home network.");
    }
    if node.who == Who::Unknown {
        says.push_str(
            " It hasn't said which device it is. It may belong to another system, such as Apple Home or Google Home.",
        );
    }
    let (behind, cut_off) = (map.behind(one), map.cut_off_without(one));
    if !behind.is_empty() && !node.is_hub() {
        let names = |all: &[usize]| {
            let names: Vec<&str> = all.iter().map(|one| map.nodes[*one].name.as_str()).collect();
            words::listed_in_short(&names)
        };
        let connect = if behind.len() == 1 { "connects" } else { "connect" };
        says.push_str(&format!(" {} {connect} through it.", names(&behind)));
        if !cut_off.is_empty() {
            let has = if cut_off.len() == 1 { "has" } else { "have" };
            says.push_str(&format!(" Without it, {} {has} no route to your hub.", names(&cut_off)));
        }
    }
    says
}

/// Only what somebody may want to do something about has the color of a warning.
fn tint(strength: Option<Strength>, style: &Style) -> Hsla {
    let c = &style.colors;
    match strength {
        // The green of a surface, because that of words is too dark for a line.
        Some(Strength::Strong) => c.added_line,
        Some(Strength::Medium) => c.pane.blend(c.added_line.opacity(0.6)),
        Some(Strength::Weak) => c.waiting,
        None => c.text_tertiary,
    }
}

/// The stronger, the thicker, for everyone who can't tell the colors apart.
fn thickness(strength: Option<Strength>) -> f32 {
    match strength {
        Some(Strength::Strong) => 3.,
        Some(Strength::Medium) => 1.75,
        Some(Strength::Weak) | None => 2.5,
    }
}

/// A circle with what it is. It lies in a box that is as large as itself.
fn face(node: &Node, size: f32, is_looked_at: bool, has_trouble: bool, cx: &mut App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let reach = reach(node) * size;
    let device = node.own().and_then(|own| own.id).and_then(|id| House::of(cx).read(cx).device(id));
    let icon = match (&node.who, &device) {
        (Who::Hub, _) => Icon::Named("homehub"),
        (_, Some(device)) => signs::icon(device),
        (Who::Device(_), None) => Icon::Chip,
        (Who::Unknown, _) if node.is_border_router => Icon::Named("speaker"),
        (Who::Unknown, _) => Icon::Named("help"),
    };
    let is_gone = node.own().is_some_and(|own| own.contact != Contact::Connected);
    let ink = match (&node.who, is_gone) {
        (Who::Hub, _) => c.on_accent,
        (Who::Unknown, _) | (_, true) => c.text_tertiary,
        _ if node.is_router() => c.accent_text,
        _ => c.text,
    };
    // The hub and its routers carry the network, and can be told from all others at once. No line shines through.
    let ground = match node.kind {
        _ if node.is_hub() => c.accent_ground,
        ThreadKind::Router if node.who != Who::Unknown => c.flyout.blend(c.accent.opacity(0.16)),
        _ => c.flyout,
    };
    let edge = if node.is_router() { c.accent.opacity(0.5) } else { c.control_border };
    let disc = div()
        .absolute()
        .inset_0()
        .rounded_full()
        .bg(ground)
        .when(!node.is_hub(), |this| this.border_1().border_color(edge))
        .when(node.who == Who::Unknown, |this| this.border_dashed())
        .when(is_looked_at, |this| this.border_2().border_color(c.accent))
        .flex()
        .items_center()
        .justify_center()
        .child(icon.size(px((reach * 0.95).round())).plain().text_color(ink));
    let glow = (node.is_hub() && size > 0.6).then(|| {
        let away = px(-GLOW * size);
        div().absolute().top(away).left(away).right(away).bottom(away).rounded_full().bg(c.accent.opacity(0.14))
    });
    let small = px((17. * size).max(12.));
    let sign = |icon: Icon, ground: Hsla, ink: Hsla| {
        div()
            .absolute()
            .right(px(-4. * size))
            .size(small)
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(ground)
            .child(icon.size(small * 0.72).plain().text_color(ink))
    };
    let trouble = has_trouble.then(|| sign(Icon::Warning, c.waiting, c.on_waiting).top(px(-4. * size)));
    let sleeps = (node.kind == ThreadKind::Sleeping && !has_trouble)
        .then(|| sign(Icon::Named("battery"), c.flyout, c.text_secondary).bottom(px(-4. * size)));
    let leads_out = node.is_border_router.then(|| sign(Icon::Globe, c.flyout, c.text_secondary).bottom(px(-4. * size)));
    div()
        .relative()
        .size(px(reach * 2.))
        .children(glow)
        .child(disc)
        .children(trouble)
        .children(sleeps)
        .children(leads_out)
}

/// What the network does, for whoever has never heard of it.
fn explanation(cx: &App) -> Card {
    let style = cx.style();
    let what = "Devices with Thread pass messages on for each other, so the network reaches further than your hub alone. Devices that are always plugged in can be routers. Battery devices connect to the router with the best signal.";
    Card::new()
        .children([div().text_strong(&style).child("How Thread works")])
        .children([div().text_caption(&style).child(what)])
}

/// How to read the picture.
fn legend(cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let entry = |sign: AnyElement, words: &'static str| {
        div().flex().items_center().gap(px(7.)).child(sign).child(div().text_caption(&style).child(words))
    };
    let line = |strength: Option<Strength>| {
        let (color, width) = match strength {
            Some(_) => (tint(strength, &style), thickness(strength)),
            None => (c.text_tertiary.opacity(0.6), 1.),
        };
        let is_dashed = strength == Some(Strength::Weak);
        let drawn = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let middle = bounds.center().y;
                let (from, to) = (point(bounds.left(), middle), point(bounds.right(), middle));
                Stroke { from, to, bend: None, width, color, is_dashed }.paint(Point::default(), window);
            },
        );
        drawn.w(px(22.)).h(px(12.)).flex_none().into_any_element()
    };
    let router = div()
        .size(px(12.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(c.accent.opacity(0.5))
        .bg(c.flyout.blend(c.accent.opacity(0.16)));
    div()
        .flex()
        .flex_wrap()
        .justify_center()
        .gap_x(px(18.))
        .gap_y(px(4.))
        .child(entry(router.into_any_element(), "Router"))
        .child(entry(line(Some(Strength::Strong)), "Strong"))
        .child(entry(line(Some(Strength::Medium)), "Medium"))
        .child(entry(line(Some(Strength::Weak)), "Weak"))
        .child(entry(line(None), "Alternative route"))
}

/// A line that is ready to be drawn.
struct Stroke {
    from: Point<Pixels>,
    to: Point<Pixels>,
    /// The point that it bends towards.
    bend: Option<Point<Pixels>>,
    width: f32,
    color: Hsla,
    is_dashed: bool,
}

impl Stroke {
    fn paint(&self, origin: Point<Pixels>, window: &mut Window) {
        let stroke = StrokeOptions { line_width: self.width, line_cap: LineCap::Round, ..Default::default() };
        let mut path = PathBuilder::stroke(px(self.width)).with_style(PathStyle::Stroke(stroke));
        if self.is_dashed {
            path = path.dash_array(&[px(self.width * 2.4), px(self.width * 2.4)]);
        }
        path.move_to(origin + self.from);
        match self.bend {
            Some(bend) => path.curve_to(origin + self.to, origin + bend),
            None => path.line_to(origin + self.to),
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, self.color);
        }
    }
}

impl Dot {
    fn takes(&self) -> Duration {
        HOP * (self.way.len().saturating_sub(1)) as u32
    }

    fn is_there(&self) -> bool {
        Instant::now() > self.begun + self.takes()
    }

    fn paint(&self, place: &impl Fn(&u16) -> Option<Point<Pixels>>, color: Hsla, window: &mut Window) {
        let now = Instant::now();
        if now < self.begun {
            return;
        }
        let hops = self.way.len() - 1;
        let gone = now.duration_since(self.begun).as_secs_f32() / HOP.as_secs_f32();
        if gone >= hops as f32 {
            return;
        }
        let gone = if self.is_sent { hops as f32 - gone } else { gone };
        let hop = (gone.floor() as usize).min(hops - 1);
        // It is a little slower where somebody passes it on.
        let share = motion::ease(gone - hop as f32);
        let (Some(from), Some(to)) = (place(&self.way[hop]), place(&self.way[hop + 1])) else { return };
        let at = from + (to - from) * share;
        for (radius, color) in [(8., color.opacity(0.18)), (4.5, color)] {
            let dot =
                Bounds { origin: at - point(px(radius), px(radius)), size: size(px(2. * radius), px(2. * radius)) };
            window.paint_quad(fill(dot, color).corner_radii(px(radius)));
        }
    }
}

impl Render for NetworkPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_old {
            self.ask(cx);
        }
        let network = match &self.network {
            Loaded::Ready(network) => network.clone(),
            Loaded::Failed(words) => {
                return could_not_load("Couldn't load the Thread network", words.clone()).into_any_element();
            }
            Loaded::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                return div().size_full().flex().justify_center().p(px(28.)).child(ring).into_any_element();
            }
        };
        let is_beside = page_width(window, cx).as_f32() > wide(ROOM_BESIDE).as_f32();
        let aside = match &self.chosen {
            Some(Chosen::Node(chosen)) => self.map.nodes.iter().position(|node| node.is_same(chosen)),
            _ => None,
        };
        let aside = match aside {
            Some(one) => self.about_node(one, cx).appears(SharedString::from(format!("about {one}"))),
            None => self.overview(&network, cx).appears("overview"),
        };
        let picture = div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.picture(window, cx)))
            .child(legend(cx).flex_none().px(PAGE_EDGE).pt(px(6.)).pb(px(14.)));
        match is_beside {
            true => div()
                .size_full()
                .flex()
                .child(div().flex_1().min_w_0().h_full().child(picture))
                .child(
                    div()
                        .id("network-aside")
                        .flex_none()
                        .w(wide(ASIDE))
                        .h_full()
                        .scrolls()
                        .pr(PAGE_EDGE)
                        .pt(px(18.))
                        .pb(px(32.))
                        .child(aside),
                )
                .into_any_element(),
            false => div()
                .id("network")
                .size_full()
                .scrolls()
                .pb(px(32.))
                .child(div().w_full().h(px(HIGH)).child(picture))
                .child(div().px(PAGE_EDGE).child(aside))
                .into_any_element(),
        }
    }
}
