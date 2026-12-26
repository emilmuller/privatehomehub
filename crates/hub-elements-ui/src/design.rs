//! Draws what the AI has designed itself, see [`hub_client::protocol::design`].
//!
//! A design only says what it means, and everything else is up to the app: colors come from the theme, whatever changes gets
//! there smoothly, and what can be pressed shows it. So a design feels like the rest of the app, whoever made it.
//!
//! - `look` is what a box looks like at one moment, and how it gets from one look to the next.
//! - `words` draws lines of words, with countdowns and clocks in them.
//! - `shapes` draws drawings, and finds what can be pressed in them.
//! - `picture` paints what the graphics card cannot draw by itself.

mod look;
mod picture;
mod shapes;
mod words;

pub(crate) use look::scheme;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AlignItems, Animation, AnimationExt, AnyElement, AnyView, App, BoxShadow, ClickEvent, Corners, Div, ElementId,
    JustifyContent, Pixels, Role as Kind, SharedString, Size, Stateful, Task, Window, canvas, div, linear_color_stop,
    linear_gradient, pulsating_between, px, relative,
};
use hub_client::protocol::{
    design::{Align, Fill, Ink, Length, Moves, Node, Order, Paint, Photo, Place, Role, Shadow},
    screens::Act,
};
use hub_design::{Scheme, Surface, Use};
use hub_ui::{KeyboardFocus, motion::Appears};
use jiff::Timestamp;
use serde_json::Map;

use self::{
    look::{Back, Change, GENTLE, Look, Measure, QUICK, hsla, rgba},
    picture::Pictures,
    words::{Ruler, Words},
};
use crate::{draw::Draw, icon, live::Room, own};

/// How often something that moves all the time is drawn.
const FRAME: u64 = 16;

/// What there is to know about one design from one moment to the next.
#[derive(Default)]
pub struct State {
    /// What was drawn last. If it is still the same, only the pointer has moved.
    node: Option<Node>,
    looks: HashMap<String, Change<Look>>,
    drawings: HashMap<String, shapes::Drawn>,
    pictures: Pictures,
    photos: HashMap<String, (Photo, Corners<Pixels>, AnyView)>,
    /// What the pointer is over.
    pointed: HashSet<String>,
    /// How large some boxes were. What they show depends on that.
    sizes: Rc<RefCell<HashMap<String, Size<Pixels>>>>,
    round: u64,
    /// Draws it again when something in it can be different.
    wake: Option<Task<()>>,
}

/// What a box gives to everything in it.
#[derive(Clone)]
struct Around {
    /// What is behind it.
    on: Surface,
    words: Words,
    in_row: bool,
    /// How much higher it stands, so that words of different sizes are on one line.
    lift: Pixels,
    /// The pointer is over the closest group.
    is_pointed: bool,
    /// Something around it can be pressed.
    is_pressed: bool,
}

/// Draws one design.
struct Artist<'p, 'a, 'b, 'c> {
    draw: &'p mut Draw<'a, 'b, 'c>,
    state: State,
    /// Where the design is, which is how [`Live`] knows its state.
    design: String,
    scheme: Scheme,
    now: Timestamp,
    /// How large a point is.
    points: f32,
    /// Whether it is something else than what was drawn before.
    is_new: bool,
    /// Whether it has never been drawn.
    is_first: bool,
    /// In how many milliseconds something in it can look different.
    changes: u64,
}

pub fn draw(draw: &mut Draw<'_, '_, '_>, node: &Node, design: &str) -> AnyElement {
    let mut state = draw.page.designs.remove(design).unwrap_or_default();
    state.round += 1;
    let is_first = state.node.is_none();
    let is_new = state.node.as_ref() != Some(node);
    let scheme = look::scheme(&draw.style);
    let on = Surface::theme(if draw.on_card { scheme.card } else { scheme.page });
    let mut artist = Artist {
        state,
        design: design.to_owned(),
        scheme,
        now: Timestamp::now(),
        points: draw.style.metrics.text,
        is_new,
        is_first,
        changes: u64::MAX,
        draw,
    };
    let around =
        Around { on, words: Words::default(), in_row: false, lift: px(0.), is_pointed: false, is_pressed: false };
    let drawn = artist.node(node, design, &around);
    artist.finish(node);
    div()
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .child(drawn)
        .appears(SharedString::from(format!("{design} rises")))
        .into_any_element()
}

impl Artist<'_, '_, '_, '_> {
    /// Remembers what was drawn, and comes back when it can be different.
    fn finish(self, node: &Node) {
        let Self { draw, mut state, design, is_new, changes, .. } = self;
        let round = state.round;
        if is_new {
            state.node = Some(node.clone());
        }
        state.looks.retain(|_, look| look.round == round);
        state.drawings.retain(|_, drawing| drawing.round == round);
        state.pictures.tidy(round, draw.cx);
        state.pointed.retain(|path| state.looks.contains_key(path));
        state.photos.retain(|path, _| state.looks.contains_key(path));
        state.sizes.borrow_mut().retain(|path, _| state.looks.contains_key(path) || state.drawings.contains_key(path));
        state.wake = match changes {
            0..=FRAME => {
                draw.window.request_animation_frame();
                None
            }
            u64::MAX => None,
            changes => Some(draw.cx.spawn(async move |live, cx| {
                // Timers can be a little early.
                cx.background_executor().timer(Duration::from_millis(changes.min(3_600_000) + 2)).await;
                let _ = live.update(cx, |_, cx| cx.notify());
            })),
        };
        draw.page.designs.insert(design, state);
    }

    fn node(&mut self, node: &Node, path: &str, around: &Around) -> AnyElement {
        let is_pointed = self.state.pointed.contains(path);
        let mut paint = node.paint.clone();
        if around.is_pointed {
            hub_design::merge(&mut paint, node.over_group.clone());
        }
        if is_pointed {
            hub_design::merge(&mut paint, node.over.clone());
        }
        let press = node.press.as_ref().filter(|press| !self.is_chosen(press));
        if node.press.is_some() && press.is_none() {
            // This is what somebody has answered.
            let ink = Some(Ink::role(Role::Accent));
            paint.shadows.push(Shadow { offset: [0.; 2], blur: 0., spread: 2., ink, inside: false });
        }
        let on = self.scheme.behind(&paint, &around.on);
        let words = around.words.inside(&node.text, &paint);
        let has_surface = paint.back.is_some() || paint.border != [0.; 4];
        let film = if press.is_some() && is_pointed && node.over == Paint::default() { 1. } else { 0. };
        let wanted = self.look(node, &paint, &on, &around.on, &words, film);
        let look = self.step(path, wanted, node);

        let inner = Around {
            on,
            words: words.clone(),
            in_row: matches!(node.place.order, Order::Right | Order::Left),
            lift: px(0.),
            is_pointed: if node.group { is_pointed } else { around.is_pointed },
            is_pressed: around.is_pressed || press.is_some(),
        };
        let mut this = div().relative();
        // What nobody can draw by itself is painted, and lies behind everything else in the box.
        let fill = paint.back.as_ref().filter(|fill| paint.blur.is_none() && !picture::is_simple(fill));
        if let Some(fill) = fill {
            let stops = self.scheme.stops(fill, &around.on);
            this = this.child(self.measured(path));
            if let Some(room) = self.size_of(path) {
                let image = self.picture(&format!("{path} back"), picture::filled(fill, &stops, room), &[], room);
                this = this.children(image.map(|(image, _)| picture::shown(image, self.corners(look.radius))));
            }
        }
        this = self.placed(this, node, &look, around, path);
        this = self.painted(this, &paint, &look, &around.on, has_surface);
        this = match node {
            Node { words: spans, .. } if !spans.is_empty() => {
                this.child(self.words(spans, &look.inks, &words, path, &inner))
            }
            Node { icon: Some(name), .. } => {
                let size = [node.place.width, node.place.height].into_iter().find_map(|length| match length? {
                    Length::Points(amount) => Some(amount.at(self.now)),
                    _ => None,
                });
                let size = size.unwrap_or(16.);
                let ink = look.inks.first().copied().unwrap_or(self.scheme.text);
                let spins = node.moves == Some(Moves::Spin);
                let is_plain = hub_design::is_plain_icon(&inner.on, words.ink(None), size, look.turned != 0. || spins);
                let icon = icon(name).size(px((size * self.points).round()));
                let icon = icon.text_color(hsla(ink)).turned(look.turned);
                let icon = if is_plain { icon.plain() } else { icon.painted() };
                let icon = if spins { icon.spins() } else { icon };
                this.flex().items_center().justify_center().child(icon)
            }
            Node { photo: Some(photo), .. } => {
                let opens = !inner.is_pressed;
                let view = self.photo(photo, path, self.corners(look.radius), opens);
                this.children(view)
            }
            Node { drawing: Some(drawing), .. } => {
                let spins = node.moves == Some(Moves::Spin);
                this.child(self.drawing(drawing, path, look.turned, spins, &inner))
            }
            Node { part: Some(part), .. } => {
                // Whatever is ready-made has the colors of the theme, and needs no paper of its own here.
                let was = std::mem::replace(&mut self.draw.on_card, true);
                let part = self.draw.part(part, &format!("{path}/part"));
                self.draw.on_card = was;
                this.child(div().w_full().child(part))
            }
            Node { inside, .. } => {
                let lifts = self.lifts(node, &words);
                let mut inner = inner;
                let mut children = Vec::with_capacity(inside.len());
                for (index, child) in inside.iter().enumerate() {
                    inner.lift = lifts.get(index).copied().unwrap_or_default();
                    children.push(self.node(child, &format!("{path}.{index}"), &inner));
                    if hub_design::is_backdrop(child) {
                        // A photo or a shade that everything after it lies on.
                        inner.on = hub_design::after(&self.scheme, child, &inner.on);
                    }
                }
                this.children(children)
            }
        };
        if film > 0. || look.film > 0. {
            let ink = self.scheme.paint(Ink::role(Role::Text), Use::Words, &on);
            let light = round(div().absolute().inset_0(), self.corners(look.radius));
            this = this.when(has_surface, |this| this.child(light.bg(hsla(ink.faded(0.06 * look.film)))));
        }
        self.alive(this, node, press.cloned(), path, &look)
    }

    /// Whether the conversation went on with these words.
    fn is_chosen(&self, press: &Act) -> bool {
        matches!((self.draw.page.answer(), press), (Some(said), Act::Ask(words)) if said.trim() == words.trim())
    }

    /// What the box should look like in the end.
    fn look(&mut self, node: &Node, paint: &Paint, on: &Surface, behind: &Surface, words: &Words, film: f32) -> Look {
        let place = &node.place;
        let mut measure = |length: Option<Length>| {
            length.map(|length| match length {
                Length::Auto => Measure::Auto,
                Length::Points(amount) => {
                    self.changes = self.changes.min(amount.changes(self.now, 0.25));
                    Measure::Points(amount.at(self.now) * self.points)
                }
                Length::Share(amount) => {
                    self.changes = self.changes.min(amount.changes(self.now, 0.0005));
                    Measure::Share(amount.at(self.now))
                }
            })
        };
        let [top, right, bottom, left] = place.inset;
        let measures = [place.width, place.height, top, right, bottom, left, place.basis].map(&mut measure);
        if let Some(opacity) = paint.opacity {
            self.changes = self.changes.min(opacity.changes(self.now, 0.004));
        }
        let stops = |back: &Fill| self.scheme.stops(back, behind);
        let back = match &paint.back {
            _ if paint.blur.is_some() => Back::NONE,
            None => Back::NONE,
            // The same as every other card of the app.
            Some(Fill::Plain(ink)) if *ink == Ink::role(Role::Card) && !behind.own && paint.shadows.is_empty() => {
                Back::Plain(rgba(self.draw.style.colors.card))
            }
            Some(Fill::Plain(ink)) => Back::Plain(self.scheme.paint(*ink, Use::Back, behind)),
            Some(fill) => {
                let angle = if let Fill::Line { angle, .. } = fill { *angle } else { 180. };
                match stops(fill)[..] {
                    [] => Back::NONE,
                    [only] => Back::Plain(only.0),
                    // Until it is painted, if it has more than these two.
                    [first, .., last] => Back::Line(angle, [first, last]),
                }
            }
        };
        let is_large = hub_design::is_large(words.size, words.weight.unwrap_or(400));
        let use_ = if is_large || node.icon.is_some() { Use::LargeWords } else { Use::Words };
        let ink = |ink: Option<Ink>| words.ink(ink);
        let inks = if node.words.is_empty() {
            vec![self.scheme.paint(ink(None), use_, on)]
        } else {
            let each = node.words.iter().map(|span| {
                let back = span.back.map(Fill::Plain);
                let on = self.scheme.behind(&Paint { back, ..Paint::default() }, on);
                self.scheme.paint(ink(span.color), use_, &on)
            });
            each.collect()
        };
        Look {
            back,
            edge: match paint.border_color {
                Some(ink) => self.scheme.paint(ink, Use::Line, behind),
                None => self.scheme.paint(Ink::role(Role::Line), Use::Line, behind),
            },
            inks,
            opacity: paint.opacity.map_or(1., |opacity| opacity.at(self.now)),
            film,
            moved: paint.moved.map(|moved| moved * self.points),
            border: paint.border,
            radius: paint.radius.map(|radius| radius * self.points),
            measures,
            grow: place.grow.unwrap_or(0.),
            turned: node.turned,
        }
    }

    /// What it looks like right now, on its way to what it should look like.
    fn step(&mut self, path: &str, wanted: Look, node: &Node) -> Look {
        let round = self.state.round;
        let moves_by_itself = {
            let place = &node.place;
            let lengths = [place.width, place.height, place.basis].into_iter().chain(place.inset).flatten();
            let is_during = |length: Length| match length {
                Length::Points(amount) | Length::Share(amount) => amount.changes(self.now, 1.) != u64::MAX,
                Length::Auto => false,
            };
            lengths.into_iter().any(is_during)
        };
        let is_still = self.draw.cx.reduce_motion() || moves_by_itself && !self.is_new;
        let change = match self.state.looks.remove(path) {
            None if self.is_first || is_still => Change::still(wanted, round),
            // It was not there a moment ago.
            None => Change::from(Look { opacity: 0., ..wanted.clone() }, wanted, GENTLE, round),
            Some(change) if change.to == wanted => change.seen(round),
            Some(_) if is_still => Change::still(wanted, round),
            Some(change) => {
                let lasts = if self.is_new { GENTLE } else { QUICK };
                Change::from(change.now().0, wanted, lasts, round)
            }
        };
        let (look, moves) = change.now();
        if moves {
            self.changes = 0;
        }
        self.state.looks.insert(path.to_owned(), change);
        look
    }

    fn corners(&self, [top_left, top_right, bottom_right, bottom_left]: [f32; 4]) -> Corners<Pixels> {
        Corners { top_left, top_right, bottom_right, bottom_left }.map(|radius| px(*radius))
    }

    fn length(&self, measure: Measure) -> gpui_kit::Length {
        match measure {
            Measure::Auto => gpui_kit::Length::Auto,
            Measure::Points(points) => px(points).into(),
            Measure::Share(share) => relative(share).into(),
        }
    }

    /// Something that never moves.
    fn plain(&self, length: Length) -> gpui_kit::Length {
        self.length(match length {
            Length::Auto => Measure::Auto,
            Length::Points(amount) => Measure::Points(amount.at(self.now) * self.points),
            Length::Share(amount) => Measure::Share(amount.at(self.now)),
        })
    }

    /// Puts the box where it belongs, and says how the things in it follow each other.
    fn placed(&mut self, mut this: Div, node: &Node, look: &Look, around: &Around, path: &str) -> Div {
        let place = &node.place;
        let points = self.points;
        if node.words.is_empty() {
            this = match place.order {
                Order::Down => this.flex().flex_col(),
                Order::Up => this.flex().flex_col_reverse(),
                Order::Right => this.flex().flex_row(),
                Order::Left => this.flex().flex_row_reverse(),
                Order::Grid(columns) => this.grid().grid_cols(columns.max(1)),
                Order::Fit(least) => {
                    let columns = self.columns(node, path, least * points);
                    this.child(self.measured(path)).grid().grid_cols(columns)
                }
            };
            if place.wrap {
                this = this.flex_wrap();
            }
            if matches!(place.order, Order::Grid(_) | Order::Fit(_)) {
                // What is in a grid can be narrower than its words.
                this = this.items_stretch();
            }
        }
        let [width, height, top, right, bottom, left, basis] =
            look.measures.map(|measure| measure.map(|measure| self.length(measure)));
        let sizes =
            |[width, height]: [Option<Length>; 2]| [width, height].map(|side| side.map(|side| self.plain(side)));
        let (least, most) = (sizes(place.least), sizes(place.most));
        let margin = place.margin.map(|side| side.map(|side| self.plain(side)));
        // Words get narrower than they would like to be, and so does everything with words in it, but never so narrow that
        // they run into what is next to them.
        let gives_way = around.in_row && !place.floats && place.shrink != Some(0.) && place.least[0].is_none();
        let narrowest = gives_way.then(|| {
            let ruler =
                Ruler { style: &self.draw.style, system: self.draw.window.text_system(), points, now: self.now };
            hub_design::least(node, &around.words, &ruler)
        });
        let is_fixed = |measure: Option<Measure>| matches!(measure, Some(Measure::Points(_)));
        let keeps = around.in_row && is_fixed(look.measures[0]) && is_fixed(look.measures[1]);
        let style = this.style();
        style.align_items = place.items.and_then(align);
        style.justify_content = place.justify.and_then(justify);
        style.align_self = place.own.and_then(align);
        let gap = place.gap.map(|gap| Some(px(gap * points).into()));
        [style.gap.width, style.gap.height] = gap;
        let padding = place.padding.map(|side| Some(px(side * points).into()));
        [style.padding.top, style.padding.right, style.padding.bottom, style.padding.left] = padding;
        [style.margin.top, style.margin.right, style.margin.bottom, style.margin.left] = margin;
        (style.size.width, style.size.height) = (width, height);
        [style.min_size.width, style.min_size.height] = least;
        [style.max_size.width, style.max_size.height] = most;
        if let Some(narrowest) = narrowest.flatten() {
            style.min_size.width = Some(px(narrowest * points).into());
        }
        style.aspect_ratio = place.ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.);
        style.flex_grow = place.grow.map(|_| look.grow);
        style.flex_shrink = place.shrink.or(keeps.then_some(0.));
        style.flex_basis = basis;
        if place.floats {
            style.position = Some(gpui_kit::Position::Absolute);
            (style.inset.top, style.inset.right, style.inset.bottom, style.inset.left) = (top, right, bottom, left);
        }
        if around.lift > px(0.) {
            style.margin.bottom = Some(around.lift.into());
        }
        let this = match place.span {
            [0, _] => this,
            [u16::MAX, _] => this.col_span_full(),
            [columns, _] => this.col_span(columns),
        };
        let this = if place.span[1] > 1 { this.row_span(place.span[1]) } else { this };
        if place.cuts { this.overflow_hidden() } else { this }
    }

    fn painted(&mut self, this: Div, paint: &Paint, look: &Look, behind: &Surface, has_surface: bool) -> Div {
        let points = self.points;
        let is_solid = match &look.back {
            Back::Plain(color) => color.0[3] >= 1.,
            Back::Line(_, stops) => stops.iter().all(|(color, _)| color.0[3] >= 1.),
        };
        let mut shadows: Vec<BoxShadow> = paint.shadows.iter().map(|shadow| self.shadow(shadow, behind)).collect();
        let casts = paint.shadows.iter().any(|shadow| !shadow.inside);
        let mut this = match look.back.clone() {
            // A shadow is under all of its box, and would be seen through it.
            Back::Plain(color) if casts && !is_solid && !behind.unknown => this.bg(hsla(color.over(behind.color))),
            Back::Plain(color) if color.0[3] > 0. => this.bg(hsla(color)),
            Back::Plain(_) => this,
            Back::Line(angle, [(from, start), (to, end)]) => {
                this.bg(linear_gradient(angle, linear_color_stop(hsla(from), start), linear_color_stop(hsla(to), end)))
            }
        };
        if let (Some(blur), Some(fill)) = (paint.blur, &paint.back) {
            // Something this soft is the same as the shadow of its shape.
            let stops = self.scheme.stops(fill, behind);
            let color = stops.iter().skip(1).fold(stops[0].0, |mixed, (color, _)| look::color(mixed, *color, 0.5));
            shadows.push(BoxShadow::new(px(0.), px(0.), hsla(color)).blur_radius(px(blur * points)));
        }
        let is_card = has_surface
            && paint.back == Some(Fill::Plain(Ink::role(Role::Card)))
            && paint.border == [0.; 4]
            && !behind.own
            && !casts;
        let border = if is_card { [1.; 4] } else { look.border };
        if border != [0.; 4] {
            let edge = if is_card { self.draw.style.colors.card_border } else { hsla(look.edge) };
            let [top, right, bottom, left] = border.map(|side| Some(px(side).into()));
            let widths = &mut this.style().border_widths;
            (widths.top, widths.right, widths.bottom, widths.left) = (top, right, bottom, left);
            this = this.border_color(edge).when(paint.dashed, |this| this.border_dashed());
        }
        this = round(this, self.corners(look.radius));
        if !shadows.is_empty() {
            this = this.shadow(shadows);
        }
        if look.opacity < 1. {
            this = this.opacity(look.opacity.max(0.));
        }
        if look.moved != [0.; 2] {
            // From where it is, also when it floats. A margin moves both.
            let [x, y] = look.moved;
            let inset = &mut this.style().inset;
            let mut add = |start: bool, by: f32| {
                let (near, far) =
                    if start { (&mut inset.left, &mut inset.right) } else { (&mut inset.top, &mut inset.bottom) };
                match (&near, &far) {
                    (Some(gpui_kit::Length::Definite(at)), _) => *near = Some(plus(*at, by)),
                    (_, Some(gpui_kit::Length::Definite(at))) => *far = Some(plus(*at, -by)),
                    _ => *near = Some(px(by).into()),
                }
            };
            add(true, x);
            add(false, y);
        }
        this
    }

    fn shadow(&self, shadow: &Shadow, behind: &Surface) -> BoxShadow {
        let [x, y] = shadow.offset.map(|offset| px(offset * self.points));
        let color = match shadow.ink {
            Some(ink) => hsla(self.scheme.paint(ink, Use::Line, behind)),
            None => self.draw.style.colors.shadow.opacity(0.8),
        };
        let drawn = BoxShadow::new(x, y, color)
            // As soft as in a browser, which counts to where it ends.
            .blur_radius(px(shadow.blur * self.points / 2.))
            .spread_radius(px(shadow.spread * self.points));
        if shadow.inside { drawn.inset() } else { drawn }
    }

    /// Lets people press it, and see what it is about.
    fn alive(&mut self, this: Div, node: &Node, press: Option<Act>, path: &str, look: &Look) -> AnyElement {
        let follows = node.group || node.over != Paint::default() || press.is_some();
        let about = told(node.about.as_deref(), press.as_ref());
        if !follows && about.is_none() && !node.place.scrolls {
            return self.moving(this, node, path);
        }
        let id = SharedString::from(path.to_owned());
        let mut this = this.id(id.clone());
        if node.place.scrolls {
            this = this.overflow_x_scroll();
        }
        if follows {
            this = this.on_hover(self.follow(path));
        }
        if let Some(about) = about {
            this = with_tooltip(this, about);
        }
        let Some(press) = press else { return self.moving(this, node, path) };
        let focus = KeyboardFocus::of(&ElementId::from(id), self.draw.window, self.draw.cx);
        let radius = px(look.radius.into_iter().fold(0., f32::max));
        let ring = focus.ring(radius, &self.draw.style);
        let name = node.about.clone().unwrap_or_else(|| words_in(node));
        let pressed = node.pressed.clone();
        let back = match &pressed.back {
            Some(Fill::Plain(ink)) => Some(hsla(self.scheme.paint(*ink, Use::Back, &Surface::theme(self.scheme.page)))),
            _ => None,
        };
        let this = this
            .role(if matches!(press, Act::Link(_) | Act::LinkOf { .. } | Act::Screen(_) | Act::Open(_)) {
                Kind::Link
            } else {
                Kind::Button
            })
            .aria_label(name)
            .cursor_pointer()
            .track_focus(&focus.handle)
            .active(move |this| match back {
                Some(back) => this.bg(back),
                None => this.opacity(0.82),
            })
            .on_click(self.press(press, node.undo.clone()))
            .children(ring);
        self.moving(this, node, path)
    }

    fn press(&self, press: Act, undo: Option<Act>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
        let live = self.draw.cx.weak_entity();
        move |_, window, cx| {
            cx.stop_propagation();
            let _ = live.update(cx, |live, cx| live.press_called(None, &press, undo.as_ref(), Map::new(), window, cx));
        }
    }

    /// Remembers whether the pointer is over it.
    fn follow(&self, path: &str) -> impl Fn(&bool, &mut Window, &mut App) + 'static + use<> {
        let (design, path) = (self.design.clone(), path.to_owned());
        let live = self.draw.cx.weak_entity();
        move |is_over, _, cx| {
            let _ = live.update(cx, |live, cx| {
                let Some(state) = live.designs.get_mut(&design) else { return };
                let is_other = if *is_over { state.pointed.insert(path.clone()) } else { state.pointed.remove(&path) };
                if is_other {
                    cx.notify();
                }
            });
        }
    }

    fn moving(&self, this: impl IntoElement + Styled + 'static, node: &Node, path: &str) -> AnyElement {
        let id = SharedString::from(format!("{path} moves"));
        let points = self.points;
        match node.moves {
            Some(Moves::Pulse) => {
                let breathes = Animation::new(Duration::from_millis(2000)).repeat();
                let breathes = breathes.with_easing(pulsating_between(0.45, 1.));
                this.with_animation(id, breathes, |this, light| this.opacity(light)).into_any_element()
            }
            Some(Moves::Bounce) => {
                let hops = Animation::new(Duration::from_millis(1000)).repeat();
                this.with_animation(id, hops, move |this, share| {
                    let height = (share * std::f32::consts::PI).sin();
                    this.top(px(-6. * points * height))
                })
                .into_any_element()
            }
            _ => this.into_any_element(),
        }
    }

    /// Goes into a box to find out how large it is.
    fn measured(&self, path: &str) -> impl IntoElement + use<> {
        let (sizes, path) = (self.state.sizes.clone(), path.to_owned());
        let live = self.draw.cx.weak_entity();
        canvas(
            move |bounds, window, _| {
                if sizes.borrow_mut().insert(path, bounds.size) != Some(bounds.size) {
                    window.on_next_frame(move |_, cx| {
                        let _ = live.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn size_of(&self, path: &str) -> Option<Size<Pixels>> {
        self.state.sizes.borrow().get(path).copied().filter(|size| size.width > px(0.) && size.height > px(0.))
    }

    fn picture(
        &mut self,
        path: &str,
        svg: String,
        ids: &[&str],
        room: Size<Pixels>,
    ) -> Option<(std::sync::Arc<gpui_kit::RenderImage>, picture::Places)> {
        let (round, scale) = (self.state.round, self.draw.window.scale_factor());
        self.state.pictures.get((&self.design, path), svg, ids, room, scale, round, self.draw.cx)
    }

    /// How many columns fit, each at least this wide.
    fn columns(&self, node: &Node, path: &str, least: f32) -> u16 {
        let usual = if self.draw.page.room() == Room::Page { 760. } else { 640. };
        let width = self.size_of(path).map_or(usual, |size| size.width.as_f32());
        let place: &Place = &node.place;
        let (gap, inside) = (place.gap[0] * self.points, width - (place.padding[1] + place.padding[3]) * self.points);
        let fit = ((inside + gap + 0.5) / (least + gap).max(1.)).floor().max(1.) as usize;
        let there = node.inside.iter().filter(|child| !child.place.floats).count().max(1);
        fit.min(there).min(24) as u16
    }

    fn photo(&mut self, photo: &Photo, path: &str, corners: Corners<Pixels>, opens: bool) -> Option<AnyView> {
        if let Some((same, round, view)) = self.state.photos.get(path)
            && (same, round) == (photo, &corners)
        {
            return Some(view.clone());
        }
        let view = own::photo(photo, corners, opens, self.draw.window, self.draw.cx)?;
        self.state.photos.insert(path.to_owned(), (photo.clone(), corners, view.clone()));
        Some(view)
    }

    /// How much higher each of these has to be so that all their words are on one line.
    fn lifts(&self, node: &Node, words: &Words) -> Vec<Pixels> {
        if node.place.items != Some(Align::Baseline) || !matches!(node.place.order, Order::Right | Order::Left) {
            return Vec::new();
        }
        let below: Vec<_> = node.inside.iter().map(|child| self.below_line(child, words)).collect();
        let most = below.iter().copied().fold(px(0.), Pixels::max);
        below.into_iter().map(|below| most - below).collect()
    }

    /// How far it is from the line that words stand on to the bottom of the box. Everything without words stands on that
    /// line itself.
    fn below_line(&self, node: &Node, around: &Words) -> Pixels {
        let words = around.inside(&node.text, &node.paint);
        let own = px((node.place.padding[2] + node.paint.border[2]) * self.points);
        if !node.words.is_empty() {
            return own + words.below_line(&self.draw.style, self.draw.window);
        }
        let mut there = node.inside.iter().filter(|child| !child.place.floats);
        let decides = if node.place.order == Order::Down { there.next_back() } else { there.next() };
        decides.map_or(px(0.), |child| own + self.below_line(child, &words))
    }
}

fn round(mut this: Div, corners: Corners<Pixels>) -> Div {
    let Corners { top_left, top_right, bottom_right, bottom_left } = corners;
    let radii = &mut this.style().corner_radii;
    (radii.top_left, radii.top_right) = (Some(top_left.into()), Some(top_right.into()));
    (radii.bottom_right, radii.bottom_left) = (Some(bottom_right.into()), Some(bottom_left.into()));
    this
}

/// What appears next to the pointer: what the design says, and what a press does if that is not obvious.
fn told(about: Option<&str>, press: Option<&Act>) -> Option<String> {
    let does = match press {
        Some(Act::Ask(words)) if !words.trim().is_empty() => Some(format!("Send “{}”", words.trim())),
        Some(Act::Link(address) | Act::LinkOf { address, .. }) => Some(address.clone()),
        _ => None,
    };
    match (about, does) {
        (Some(about), Some(does)) => Some(format!("{about}\n{does}")),
        (about, does) => about.map(str::to_owned).or(does),
    }
}

fn with_tooltip(this: Stateful<Div>, words: String) -> Stateful<Div> {
    let words = SharedString::from(words);
    this.tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
}

fn words_in(node: &Node) -> String {
    let mut words: Vec<&str> = Vec::new();
    collect(node, &mut words);
    words.join(" ")
}

fn collect<'n>(node: &'n Node, words: &mut Vec<&'n str>) {
    words.extend(node.words.iter().map(|span| span.text.trim()));
    node.inside.iter().for_each(|child| collect(child, words));
}

fn align(align: Align) -> Option<AlignItems> {
    Some(match align {
        Align::Start => AlignItems::FlexStart,
        Align::Center => AlignItems::Center,
        // Those on one line of words are lifted to it from the bottom.
        Align::End | Align::Baseline => AlignItems::FlexEnd,
        Align::Stretch => AlignItems::Stretch,
        Align::Between | Align::Around | Align::Evenly => return None,
    })
}

fn justify(align: Align) -> Option<JustifyContent> {
    Some(match align {
        Align::Start => JustifyContent::FlexStart,
        Align::Center => JustifyContent::Center,
        Align::End => JustifyContent::FlexEnd,
        Align::Stretch => JustifyContent::Stretch,
        Align::Between => JustifyContent::SpaceBetween,
        Align::Around => JustifyContent::SpaceAround,
        Align::Evenly => JustifyContent::SpaceEvenly,
        Align::Baseline => return None,
    })
}

fn plus(at: gpui_kit::DefiniteLength, by: f32) -> gpui_kit::Length {
    use gpui_kit::{AbsoluteLength, DefiniteLength};
    match at {
        DefiniteLength::Absolute(AbsoluteLength::Pixels(at)) => (at + px(by)).into(),
        // Nothing can be both, and a share of the box matters more.
        other => gpui_kit::Length::Definite(other),
    }
}
