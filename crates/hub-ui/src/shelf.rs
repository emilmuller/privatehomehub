//! Panes beside each other that fill a row together. When one comes, goes or gets wider, the others glide to where they
//! stand then.
//!
//! [`stand`] finds out how wide each of them is, and [`shelf`] draws them. Every pane says how much room it needs and how
//! much it takes of what is left, so nobody has to know what else is there.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    SharedString, Size, SpringConfig, Style, Window, div, point, px, size,
};

use crate::spring::{Spring, Springs};

/// How wide a pane wants to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wide {
    /// It needs this much.
    pub least: Pixels,
    /// How much of the row it takes, compared with the others.
    pub share: f32,
    /// More would only be empty.
    pub most: Pixels,
}

/// Where each of the panes stands, in rows that are this wide and high, with `gap` between them. There is one row if all of
/// them have room beside each other, and as few as possible otherwise.
pub fn stand(panes: &[Wide], width: Pixels, height: Pixels, gap: Pixels) -> Vec<Bounds<Pixels>> {
    let needs = |row: &[Wide]| row.iter().fold(-gap, |all, pane| all + pane.least + gap);
    let mut rows: Vec<Vec<Wide>> = Vec::new();
    for pane in panes {
        match rows.last_mut().filter(|row| needs(row) + gap + pane.least <= width) {
            Some(row) => row.push(*pane),
            None => rows.push(vec![*pane]),
        }
    }
    let mut all = Vec::with_capacity(panes.len());
    for (index, row) in rows.iter().enumerate() {
        let top = (height + gap) * index as f32;
        let mut left = px(0.);
        for wide in widths(row, width - gap * (row.len() - 1) as f32) {
            // An edge between two pixels is not sharp.
            let (from, until) = (left.round(), (left + wide).round());
            all.push(Bounds { origin: point(from, top), size: size(until - from, height) });
            left += wide + gap;
        }
    }
    all
}

/// Gives everybody their share of the room, but nobody less than they need or more than they can use.
fn widths(row: &[Wide], room: Pixels) -> Vec<Pixels> {
    let mut widths: Vec<Option<Pixels>> = vec![None; row.len()];
    loop {
        let open = || row.iter().zip(&widths).filter(|(_, wide)| wide.is_none());
        let left = room - widths.iter().flatten().fold(px(0.), |all, wide| all + *wide);
        let shares: f32 = open().map(|(pane, _)| pane.share).sum();
        if shares <= 0. {
            break;
        }
        let part = |pane: &Wide| left * (pane.share / shares);
        // Those that need more than their share are settled first, because they leave less for the others.
        let needs = open().any(|(pane, _)| part(pane) < pane.least);
        let mut has_settled = false;
        for (pane, wide) in row.iter().zip(&mut widths).filter(|(_, wide)| wide.is_none()) {
            let (part, least, most) = (part(pane), pane.least, pane.most.max(pane.least));
            if needs && part < least {
                (*wide, has_settled) = (Some(least.min(room)), true);
            } else if !needs && part > most {
                (*wide, has_settled) = (Some(most.min(room)), true);
            }
        }
        if !has_settled {
            let parts: Vec<Pixels> = row.iter().map(part).collect();
            widths.iter_mut().zip(parts).for_each(|(wide, part)| *wide = wide.or(Some(part)));
        }
    }
    widths.into_iter().flatten().collect()
}

/// How a pane gets to its place.
const GOES: SpringConfig = SpringConfig::new(300., 32., 1.);
/// How it comes into view.
const COMES: SpringConfig = SpringConfig::new(170., 26., 1.);
/// How it goes out of view.
const LEAVES: SpringConfig = SpringConfig::new(900., 60., 1.);
/// How much smaller it is in the end.
const SHRINKS: f32 = 0.05;
/// Seconds between one and the next, when several come together.
const WAVE: f32 = 0.05;
/// How far below its place it begins.
const BELOW: f32 = 18.;

pub fn shelf(id: impl Into<ElementId>) -> Shelf {
    Shelf { id: id.into(), whole: Size::default(), from_bottom: false, leaves: None, panes: Vec::new() }
}

pub struct Shelf {
    id: ElementId,
    whole: Size<Pixels>,
    from_bottom: bool,
    leaves: Option<Ground>,
    panes: Vec<Pane>,
}

type Ground = Box<dyn Fn(&mut App) -> AnyElement>;

struct Pane {
    id: SharedString,
    place: Bounds<Pixels>,
    ground: AnyElement,
    content: AnyElement,
}

impl Shelf {
    /// For a page that ends at the bottom of the window. When there are more rows, the others stay where they are.
    pub fn from_bottom(mut self, from_bottom: bool) -> Self {
        self.from_bottom = from_bottom;
        self
    }

    /// What there is of a pane that has just gone, for the moment in which it fades.
    pub fn leaves<E: IntoElement>(mut self, ground: impl Fn(&mut App) -> E + 'static) -> Self {
        self.leaves = Some(Box::new(move |cx| ground(cx).into_any_element()));
        self
    }

    /// `ground` is what it lies on. Both are as large as the pane is at every moment.
    pub fn pane(
        mut self,
        id: impl Into<SharedString>,
        place: Bounds<Pixels>,
        ground: impl IntoElement,
        content: impl IntoElement,
    ) -> Self {
        let (ground, content) = (ground.into_any_element(), content.into_any_element());
        let end = place.bottom_right();
        self.whole = size(self.whole.width.max(end.x), self.whole.height.max(end.y));
        self.panes.push(Pane { id: id.into(), place, ground, content });
        self
    }
}

/// Where it is, how large, and how much of it is there.
#[derive(Debug, Clone, Copy)]
struct Moving {
    now: [Spring; 4],
    light: Spring,
    /// How many seconds it still waits for the others.
    waits: f32,
}

impl Moving {
    fn bounds(&self) -> Bounds<Pixels> {
        let [x, y, w, h] = self.now.map(|side| px(side.now()));
        Bounds { origin: point(x, y), size: size(w.max(px(0.)), h.max(px(0.))) }
    }
}

#[derive(Default)]
struct Known {
    springs: Springs,
    panes: HashMap<SharedString, Moving>,
    high: Option<Spring>,
    /// How wide the row was. In another window everything is somewhere else at once.
    room: Option<Pixels>,
}

/// A pane and where it should be: left, top, width and height.
type Wanted = (SharedString, [f32; 4]);

impl Known {
    /// Goes on to this moment, and tells where everything is and how high all of it.
    fn go_on(&mut self, wanted: &[Wanted], high: f32, room: Pixels) -> Laid {
        let springs = &mut self.springs;
        let is_first = self.room.is_none();
        if self.room.replace(room) != Some(room) {
            self.high = None;
            self.panes.retain(|known, _| wanted.iter().any(|(id, _)| id == known));
            for (id, to) in wanted {
                self.panes.entry(id.clone()).and_modify(|pane| pane.now = to.map(Spring::at));
            }
        }
        let high = springs.send(self.high.get_or_insert(Spring::at(high)), high, GOES, 0.2);
        let mut panes = HashMap::with_capacity(wanted.len());
        for (index, (id, to)) in wanted.iter().enumerate() {
            // One that comes alone does not wait for anybody.
            let waits = if is_first { WAVE * index as f32 } else { 0. };
            let new = || Moving { now: to.map(Spring::at), light: Spring::at(0.), waits };
            let mut pane = self.panes.remove(id).unwrap_or_else(new);
            for (side, to) in pane.now.iter_mut().zip(to) {
                springs.send(side, *to, GOES, 0.2);
            }
            // It keeps asking for pictures while it waits, because it is not where it goes.
            pane.waits = if springs.is_still() { 0. } else { (pane.waits - springs.since()).max(0.) };
            if pane.waits > 0. {
                springs.go_on();
            } else {
                springs.send(&mut pane.light, 1., COMES, 0.004);
            }
            panes.insert(id.clone(), pane);
        }
        let mut left = Vec::new();
        for (id, mut pane) in self.panes.drain() {
            if springs.send(&mut pane.light, 0., LEAVES, 0.01) > 0. {
                left.push(pane);
                panes.insert(id, pane);
            }
        }
        self.panes = panes;
        let places = wanted.iter().map(|(id, _)| self.panes[id]).collect();
        Laid { places, left, high: px(high) }
    }
}

pub struct Laid {
    places: Vec<Moving>,
    /// Where those are that have just gone.
    left: Vec<Moving>,
    high: Pixels,
}

impl Element for Shelf {
    type RequestLayoutState = Laid;
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        let high = self.whole.height.as_f32();
        let base = if self.from_bottom { high } else { 0. };
        let wanted = self.panes.iter().map(|Pane { id, place: Bounds { origin, size }, .. }| {
            let to = [origin.x.as_f32(), origin.y.as_f32() - base, size.width.as_f32(), size.height.as_f32()];
            (id.clone(), to)
        });
        let wanted: Vec<Wanted> = wanted.collect();
        let room = window.viewport_size().width;
        let go_on = |known: Option<Known>, window: &mut Window| {
            let mut known = known.unwrap_or_default();
            known.springs.begin(cx);
            let now = known.go_on(&wanted, high, room);
            known.springs.end(window);
            (now, known)
        };
        let laid = match id {
            Some(id) => window.with_element_state(id, go_on),
            None => go_on(None, window).0,
        };
        let style = Style {
            size: Size { width: self.whole.width.into(), height: laid.high.into() },
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), laid)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let base = if self.from_bottom { laid.high } else { px(0.) };
        for (pane, place) in self.panes.iter_mut().zip(&laid.places) {
            let (now, light) = (place.bounds(), place.light.now().clamp(0., 1.));
            let take = |element: &mut AnyElement| std::mem::replace(element, div().into_any_element());
            let is_there = now.size == pane.place.size;
            pane.content = div()
                .relative()
                .size_full()
                .when(light < 1., |this| this.opacity(light))
                .child(take(&mut pane.ground))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(!is_there, |this| this.overflow_hidden())
                        .child(take(&mut pane.content)),
                )
                .into_any_element();
            pane.content.layout_as_root(now.size.map(AvailableSpace::Definite), window, cx);
            let origin = bounds.origin + now.origin + point(px(0.), base + px(BELOW * (1. - light)));
            pane.content.prepaint_at(origin, window, cx);
        }
        let Some(ground) = &self.leaves else { return Vec::new() };
        let left = laid.left.iter().map(|place| {
            let (now, light) = (place.bounds(), place.light.now().clamp(0., 1.));
            let smaller = now.size.map(|side| side * (SHRINKS * (1. - light)));
            let mut element = div().relative().size_full().opacity(light).child(ground(cx)).into_any_element();
            element.layout_as_root((now.size - smaller).map(AvailableSpace::Definite), window, cx);
            let middle = point(smaller.width / 2., smaller.height / 2. + base);
            element.prepaint_at(bounds.origin + now.origin + middle, window, cx);
            element
        });
        left.collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Laid,
        left: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // The others go over them.
        left.iter_mut().for_each(|pane| pane.paint(window, cx));
        self.panes.iter_mut().for_each(|pane| pane.content.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Wide = Wide { least: px(150.), share: 0.6, most: px(240.) };
    const MEDIUM: Wide = Wide { least: px(240.), share: 1., most: px(420.) };
    const LARGE: Wide = Wide { least: px(340.), share: 1.5, most: px(620.) };

    fn rows(panes: &[Wide], width: f32) -> Vec<Vec<f32>> {
        let mut rows: Vec<Vec<f32>> = Vec::new();
        let mut last = px(-1.);
        for place in stand(panes, px(width), px(200.), px(14.)) {
            if place.top() != last {
                (last, rows) = (place.top(), rows.into_iter().chain([vec![]]).collect());
            }
            rows.last_mut().unwrap().push(place.size.width.as_f32());
        }
        rows
    }

    #[test]
    fn they_fill_the_row_together() {
        assert_eq!(rows(&[LARGE, MEDIUM, MEDIUM], 1197.), [[501., 334., 334.]]);
        assert_eq!(rows(&[LARGE, MEDIUM, MEDIUM, SMALL], 1197.), [[423., 281., 282., 169.]]);
        // One alone doesn't become as wide as the window.
        assert_eq!(rows(&[MEDIUM], 1197.), [[420.]]);
        assert_eq!(rows(&[], 1197.), Vec::<Vec<f32>>::new());
    }

    #[test]
    fn nobody_has_less_than_they_need() {
        assert_eq!(rows(&[LARGE, MEDIUM, MEDIUM], 848.), [[340., 240., 240.]]);
        assert_eq!(rows(&[LARGE, SMALL, SMALL], 700.), [[372., 150., 150.]]);
        // What has no room goes below.
        assert_eq!(rows(&[LARGE, MEDIUM, MEDIUM], 800.), [vec![472., 314.], vec![420.]]);
        assert_eq!(rows(&[LARGE, MEDIUM, SMALL, SMALL], 340.), [vec![340.], vec![340.], vec![163., 163.]]);
        // The smallest window that there can be.
        assert_eq!(rows(&[LARGE], 300.), [[300.]]);
    }
}
