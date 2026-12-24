//! Directions from one place to another. The hub finds the way itself, for each way to go at the same time.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Role, SharedString, Task, div, px};
use hub_app::{Account, failure, online};
use hub_map::{Route, Spot, Step, Turn, Way};
use hub_ui::{ActiveStyle, Button, Icon, Notice, StyledText, Tone, progress_ring, region, side_heading};

use crate::page::MapPage;

/// Where somebody starts, or where they want to go.
#[derive(Debug, Clone, PartialEq)]
pub struct End {
    pub name: SharedString,
    pub spot: Spot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    From,
    To,
}

/// What came of looking for a way.
#[derive(Debug, Clone, PartialEq)]
enum Found {
    Waiting,
    Route(Route),
    /// There is none, or it is too far.
    Nothing,
    Failed(SharedString),
}

pub const WAYS: [Way; 3] = [Way::Walk, Way::Bike, Way::Drive];

pub struct Directions {
    pub from: Option<End>,
    pub to: Option<End>,
    way: Way,
    found: [Found; 3],
    /// The place that is chosen next.
    pub picking: Option<Side>,
    _asking: Vec<Task<()>>,
}

impl Directions {
    pub fn new(from: Option<End>, to: Option<End>) -> Self {
        let picking = match (&from, &to) {
            (None, _) => Some(Side::From),
            (_, None) => Some(Side::To),
            _ => None,
        };
        // Nobody walks to another town.
        let way = match from.as_ref().zip(to.as_ref()) {
            Some((from, to)) if from.spot.distance(to.spot) < 2_000. => Way::Walk,
            _ => Way::Drive,
        };
        Self { from, to, way, found: [const { Found::Waiting }; 3], picking, _asking: Vec::new() }
    }

    pub fn route(&self) -> Option<&Route> {
        match &self.found[self.way as usize] {
            Found::Route(route) => Some(route),
            _ => None,
        }
    }

    pub fn ends(&self) -> impl Iterator<Item = (Side, &End)> {
        let from = self.from.as_ref().map(|end| (Side::From, end));
        from.into_iter().chain(self.to.as_ref().map(|end| (Side::To, end)))
    }

    pub fn pick(&mut self, end: End) {
        match self.picking.take() {
            Some(Side::From) => self.from = Some(end),
            Some(Side::To) | None => self.to = Some(end),
        }
        self.picking = match (&self.from, &self.to) {
            (None, _) => Some(Side::From),
            (_, None) => Some(Side::To),
            _ => None,
        };
    }
}

impl MapPage {
    /// Asks for all ways to go, so that people can compare them.
    pub(crate) fn find_way(&mut self, cx: &mut Context<Self>) {
        self.draw_way(cx);
        let session = Account::session(cx);
        let Some(directions) = &mut self.directions else { return };
        directions.found = [const { Found::Waiting }; 3];
        let Some((from, to)) = directions.from.as_ref().zip(directions.to.as_ref()) else { return cx.notify() };
        let (from, to) = (from.spot, to.spot);
        let ask = |way: Way| {
            let session = session.clone();
            let call = online(cx, async move { session.directions(from, to, way).await });
            cx.spawn(async move |this: gpui_kit::WeakEntity<Self>, cx: &mut gpui_kit::AsyncApp| {
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    let found = match answer {
                        Ok(Some(route)) => Found::Route(route),
                        Ok(None) => Found::Nothing,
                        Err(error) => Found::Failed(failure(&error, cx)),
                    };
                    let Some(directions) = &mut this.directions else { return };
                    directions.found[way as usize] = found;
                    if directions.way == way {
                        this.draw_way(cx);
                    }
                    cx.notify();
                });
            })
        };
        // The one that is on the screen first.
        directions._asking = WAYS.map(ask).into();
        cx.notify();
    }

    /// Puts the way on the map and goes there.
    fn draw_way(&mut self, cx: &mut Context<Self>) {
        let line = self.directions.as_ref().and_then(Directions::route).map(|route| route.line.clone());
        let line = line.unwrap_or_default();
        self.map.update(cx, |map, cx| {
            if !line.is_empty() {
                map.visit(&line, cx);
            }
            map.set_line(line, cx);
        });
        self.arrange(cx);
    }

    pub(crate) fn directions(&self, directions: &Directions, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let end = |side: Side, end: Option<&End>| {
            let (label, empty) = match side {
                Side::From => ("From", "Choose a starting point"),
                Side::To => ("To", "Choose a destination"),
            };
            let is_picking = directions.picking == Some(side);
            let words = end.map_or(SharedString::from(empty), |end| end.name.clone());
            div()
                .id(label)
                .role(Role::Button)
                .aria_label(format!("{label}: {words}"))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(36.))
                .px(px(10.))
                .rounded(style.metrics.control_radius)
                .border_1()
                .border_color(if is_picking { c.accent } else { c.divider })
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_end(side, window, cx)))
                .child(div().w(px(34.)).flex_none().text_caption(&style).text_color(c.text_tertiary).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_body(&style)
                        .when(end.is_none(), |this| this.text_color(c.text_secondary))
                        .child(words),
                )
        };
        let turned = cx.listener(|this, _, _, cx| {
            if let Some(directions) = &mut this.directions {
                std::mem::swap(&mut directions.from, &mut directions.to);
                directions.picking = None;
                this.find_way(cx);
            }
        });
        let top = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(end(Side::From, directions.from.as_ref()))
                    .child(end(Side::To, directions.to.as_ref())),
            )
            .child(Button::icon_only("swap", Icon::MoreUpDown, "Swap start and destination").on_click(turned));
        let has_both = directions.from.is_some() && directions.to.is_some() && directions.picking.is_none();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(top)
            .when(directions.picking.is_some(), |this| {
                let words = "Search for a place, or click on the map.";
                this.child(div().px(px(4.)).text_body(&style).text_color(c.text_secondary).child(words))
            })
            .when(has_both, |this| {
                this.child(self.ways(directions, cx)).child(self.steps(&directions.found[directions.way as usize], cx))
            })
            .into_any_element()
    }

    fn ways(&self, directions: &Directions, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let tab = |way: Way| {
            let (name, icon) = looks(way);
            let is_here = directions.way == way;
            let found = &directions.found[way as usize];
            let time: SharedString = match found {
                Found::Route(route) => duration(route.seconds).into(),
                Found::Waiting => "…".into(),
                Found::Nothing | Found::Failed(_) => "–".into(),
            };
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(format!("{name}, {time}"))
                .aria_selected(is_here)
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.))
                .py(px(8.))
                .rounded(style.metrics.control_radius)
                .when(is_here, |this| this.bg(c.selected))
                .when(!is_here, |this| this.hover(|this| this.bg(c.subtle_hover)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(directions) = &mut this.directions {
                        directions.way = way;
                        this.draw_way(cx);
                    }
                }))
                .child(icon.size(px(18.)).text_color(if is_here { c.accent_text } else { c.text_secondary }))
                .child(div().text_caption(&style).whitespace_nowrap().text_color(c.text).child(time))
        };
        div().flex().gap(px(4.)).children(WAYS.map(tab)).into_any_element()
    }

    fn steps(&self, found: &Found, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let route = match found {
            Found::Route(route) => route,
            Found::Waiting => {
                let ring = progress_ring("way", px(24.), cx);
                return div().flex().justify_center().py(px(20.)).child(ring).into_any_element();
            }
            Found::Nothing => {
                let words = "No route found.";
                return div().px(px(4.)).text_body(&style).text_color(c.text_secondary).child(words).into_any_element();
            }
            Found::Failed(words) => {
                return Notice::new(Tone::Critical, "Couldn't get directions").text(words.clone()).into_any_element();
            }
        };
        let summary = div()
            .px(px(4.))
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(div().text_subtitle(&style).child(duration(route.seconds)))
            .child(div().text_body(&style).text_color(c.text_secondary).child(region().distance(route.metres)));
        let step = |(number, step): (usize, &Step)| {
            let at = step.at;
            let words = instruction(step);
            let length = region().distance(step.metres);
            div()
                .id(("step", number))
                .role(Role::Button)
                .aria_label(format!("{words}, {length}"))
                .flex()
                .items_center()
                .gap(px(11.))
                .px(px(8.))
                .py(px(7.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.map.update(cx, |map, cx| map.visit(&[at], cx));
                }))
                .child(arrow(step.turn).size(px(16.)).flex_none().text_color(c.text_secondary))
                .child(div().flex_1().min_w_0().text_body(&style).child(words))
                .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(length))
        };
        div()
            .flex()
            .flex_col()
            .child(summary)
            .child(side_heading("Steps", cx))
            .children(route.steps.iter().enumerate().map(step).collect::<Vec<_>>())
            .into_any_element()
    }
}

fn looks(way: Way) -> (&'static str, Icon) {
    match way {
        Way::Walk => ("Walk", Icon::Named("walk")),
        Way::Bike => ("Bike", Icon::Named("bike")),
        Way::Drive => ("Drive", Icon::Named("car")),
    }
}

fn arrow(turn: Turn) -> Icon {
    match turn {
        Turn::Start => Icon::Place,
        Turn::Straight => Icon::Up,
        Turn::Left => Icon::Named("back"),
        Turn::Right => Icon::Forward,
        Turn::Back => Icon::Undo,
    }
}

fn instruction(step: &Step) -> String {
    let street = &step.street;
    match (step.turn, street.is_empty()) {
        (Turn::Start, true) => "Start".into(),
        (Turn::Start, false) => format!("Start on {street}"),
        (Turn::Straight, true) => "Continue straight".into(),
        (Turn::Straight, false) => format!("Continue on {street}"),
        (Turn::Left, true) => "Turn left".into(),
        (Turn::Left, false) => format!("Turn left onto {street}"),
        (Turn::Right, true) => "Turn right".into(),
        (Turn::Right, false) => format!("Turn right onto {street}"),
        (Turn::Back, true) => "Make a U-turn".into(),
        (Turn::Back, false) => format!("Make a U-turn onto {street}"),
    }
}

/// Such as `41 min` or `2 h 5 min`.
fn duration(seconds: f64) -> String {
    let minutes = (seconds / 60.).round().max(1.) as u64;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// Where somebody is most likely to start.
pub fn home(cx: &App) -> Option<End> {
    let home = hub_app::HomeLocation::get(cx)?;
    Some(End { name: "Home".into(), spot: Spot { latitude: home.latitude, longitude: home.longitude } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_to_do() {
        let at = Spot { latitude: 0., longitude: 0. };
        let step = |turn, street: &str| instruction(&Step { turn, street: street.into(), metres: 10., at });
        assert_eq!(step(Turn::Left, "Storgata"), "Turn left onto Storgata");
        assert_eq!(step(Turn::Straight, ""), "Continue straight");
        assert_eq!(
            (duration(20.), duration(3600.), duration(7500.)),
            ("1 min".into(), "1 h".into(), "2 h 5 min".into())
        );
    }
}
