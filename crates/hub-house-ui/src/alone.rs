//! The widget of one device: how it is, and what people do with it the most. A click does what it does on the page. Beside
//! that, there are its other controls and what it was over the last day, as far as there is room. All of it comes from what
//! the device says it understands, so every one has a widget: a lamp, a sensor, and one that is only a program.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, MouseButton, Pixels, SharedString, Size, Window, div, px,
};
use hub_app::{go_to, words::ago};
use hub_client::protocol::house::{Device, DeviceKind};
use hub_ui::{
    ActiveStyle, Button, HomeTile, Icon, Kind, Picked, StyledText, TILE_RADIUS, large_number, motion::Appears, region,
    tile_figure, tile_name,
};
use hub_views::house::{self, Asked, step};
use uuid::Uuid;

use crate::{
    HOUSE, controls,
    history::{History, Place},
    page, signs,
    state::{House, act, follow_house},
};

/// How wide the part is that says how the device is, where something stands beside it.
const HEAD: Pixels = px(132.);
const GAP: Pixels = px(20.);
/// Less room than this isn't enough for a line to drag along, or for a graph.
const LEAST: Pixels = px(112.);
/// As high as a small widget has room for.
const ROW: Pixels = px(116.);
const SIGN: Pixels = px(36.);

pub struct DeviceWidget {
    id: Uuid,
    room: Size<Pixels>,
    history: Option<Entity<History>>,
}

/// The device, or the lamp that it controls since somebody has put it there.
fn now(id: Uuid, house: &House) -> Option<Device> {
    let device = house.device(id)?;
    Some(device.part_of.and_then(|id| house.device(id)).unwrap_or(device))
}

/// Its name, as long as it is known.
fn find<T>(id: Uuid, cx: &mut App, what: impl Fn(&Device) -> T) -> Option<T> {
    now(id, House::of(cx).read(cx)).as_ref().map(what)
}

impl DeviceWidget {
    pub fn new(id: Uuid, cx: &mut Context<Self>) -> Self {
        follow_house(cx);
        Self { id, room: Size::default(), history: None }
    }

    /// All that somebody might want on the desktop, in the order of the page.
    pub fn all(cx: &mut App) -> Vec<Uuid> {
        let house = House::of(cx).read(cx);
        let all = house.devices().unwrap_or_default();
        house::find(&all, &house.layout(), &[], &Asked::default()).into_iter().map(|device| device.id).collect()
    }

    /// None for one that is gone, or that the hub has not told about yet.
    pub fn name(id: Uuid, cx: &mut App) -> Option<SharedString> {
        find(id, cx, |device| device.name.clone().into())
    }

    /// The same for a list, where several can have the same name.
    pub fn full_name(id: Uuid, cx: &mut App) -> Option<SharedString> {
        let all = House::of(cx).read(cx).devices()?;
        Some(house::full_name(house::whole(&all, id)?, &all).into())
    }

    pub fn icon(id: Uuid, cx: &mut App) -> Icon {
        find(id, cx, signs::icon).unwrap_or(HOUSE.icon)
    }

    /// Whether it can fill a large widget.
    pub fn has_more(id: Uuid, cx: &App) -> bool {
        let device = hub_app::kept::<House>(cx).and_then(|house| now(id, house.read(cx)));
        device.is_some_and(|device| device.details.graph.is_some())
    }

    /// The view for a pane this large. None until the hub has answered.
    pub fn draw(this: &Entity<Self>, room: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
        House::of(cx).read(cx).loaded().ready()?;
        if this.read(cx).room != room {
            this.update(cx, |this, cx| {
                this.room = room;
                cx.notify();
            });
        }
        Some(this.clone().into_any_element())
    }

    /// What there is to do with it, for the menu of its widget.
    pub fn offers(this: &Entity<Self>, cx: &App) -> (Vec<Picked>, Rc<dyn Fn(usize, &mut App)>) {
        let house = hub_app::kept::<House>(cx);
        let device = house.and_then(|house| now(this.read(cx).id, house.read(cx)));
        match device.filter(|device| device.details.inside.is_some()) {
            Some(device) => {
                let details = Picked::from("Details").icon(Icon::Info);
                (vec![details], Rc::new(move |_, cx| page::show_details(&device, cx)))
            }
            None => {
                let open = Picked::from("Open Smart home").icon(HOUSE.icon);
                (vec![open], Rc::new(|_, cx| go_to(HOUSE.id, cx)))
            }
        }
    }

    /// The graph of its main value. It is only asked for where somebody sees it.
    fn graph(&mut self, device: &Device, high: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = device.details.graph.as_ref()?;
        let place = Place::Pane(high);
        let make = || cx.new(|cx| History::new(device.id, key.clone(), place, cx));
        let history = self.history.get_or_insert_with(make).clone();
        history.update(cx, |history, cx| {
            history.show(key, cx);
            history.stand(place, cx);
        });
        Some(history.into_any_element())
    }
}

/// What it says in large letters, and a line below that.
fn head(device: &Device, trouble: Option<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    let sign = signs::badge(device, SIGN, &style);
    let place = || device.room.clone().unwrap_or_else(|| ago(device.changed_at));
    let target = device.target.filter(|_| device.reachable && device.can("target"));
    let Some(target) = target else {
        let how = if device.kind == DeviceKind::Scene { "Run".to_owned() } else { house::how(device, region()) };
        return tile_figure(sign, how, trouble.unwrap_or_else(|| place().into()), cx);
    };
    // What people change is large here, and between the buttons that change it.
    let turn = |name: &'static str, icon: &'static str, words: &'static str, turns: f64| {
        let of = device.clone();
        Button::icon_only(name, Icon::Named(icon), words)
            .on_click(move |_, window, cx| act(&of, step(&of, turns), window, cx))
    };
    let number = house::measure(target, device.unit.as_deref(), region());
    let row = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        // The icons stand where the words begin and end.
        .mx(px(-6.))
        .child(untouched(turn("less", "minus", "Decrease", -1.)))
        .child(large_number(number, px(26.), cx).ml(px(0.)))
        .child(untouched(turn("more", "add", "Increase", 1.)));
    let how = trouble.unwrap_or_else(|| match house::how_beside(device, region()) {
        how if how.is_empty() => place().into(),
        how => how.into(),
    });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(div().flex_1().min_h_0().child(sign))
        .child(row)
        .child(div().truncate().text_caption(&style).child(how))
}

/// Keeps the mouse for what is in it. Otherwise a click would use the device, and dragging would move the widget.
fn untouched(content: impl IntoElement) -> Div {
    div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(content)
}

/// What else can be done with it, one below the other.
fn others(device: &Device, cx: &App) -> Option<Div> {
    /// How high a line to drag along is with its name, and a row of buttons, with the room below them.
    const LINE: Pixels = px(60.);
    if !device.reachable {
        return None;
    }
    let mut parts: Vec<AnyElement> = Vec::new();
    parts.extend(controls::level(device, &controls::at_once(), &cx.style()).map(IntoElement::into_any_element));
    if device.kind == DeviceKind::Light {
        parts.extend(controls::light(device, &controls::at_once()));
    }
    let deeds = controls::deeds(device, true);
    if !deeds.is_empty() && device.kind != DeviceKind::Scene {
        parts.push(div().flex().gap(px(6.)).children(deeds).into_any_element());
    }
    parts.truncate((ROW / LINE).round() as usize);
    let has_any = !parts.is_empty();
    has_any.then(|| untouched(div().flex().flex_col().gap(px(14.)).children(parts)))
}

impl Render for DeviceWidget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (style, id) = (cx.style(), self.id);
        let key = SharedString::from(format!("widget of {id}"));
        let house = House::of(cx);
        let Some(device) = now(id, house.read(cx)) else {
            let words = div().text_caption(&style).child("This device no longer exists");
            let open = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(HOUSE.id, cx);
            let tile = HomeTile::new(key, "This device no longer exists", open);
            return div().size_full().child(tile.justified().child(tile_name("Device", None, cx)).child(words));
        };
        let trouble = house.read(cx).trouble(device.id);
        let inside = HomeTile::inside(self.room);
        let head = head(&device, trouble, cx);

        // Beside it, or below it where a widget is as high as it is wide.
        let beside = inside.width - HEAD - GAP;
        let is_high = inside.height > ROW * 2.;
        let others = if beside >= LEAST { others(&device, cx) } else { None };
        let has_room = match (is_high, &others) {
            (true, _) => true,
            (false, None) => beside >= LEAST,
            (false, Some(_)) => beside >= LEAST * 2. + GAP,
        };
        let below = if is_high { inside.height - ROW - GAP } else { inside.height };
        let graph = if has_room { self.graph(&device, below, cx) } else { None };
        let has_column = others.is_some() || (graph.is_some() && !is_high);
        let head = if has_column { head.flex_none().w(HEAD).h_full() } else { head };
        let column = |part: AnyElement| div().flex_1().min_w_0().child(part);
        let (graph_beside, graph_below) = if is_high { (None, graph) } else { (graph, None) };
        let row = div()
            .flex()
            .gap(GAP)
            .min_h_0()
            .map(|this| if graph_below.is_some() { this.h(ROW).flex_none() } else { this.flex_1() })
            .child(head)
            .children(others.map(|others| column(others.into_any_element())))
            .children(graph_beside.map(column));

        let (clicked, all) = (device.clone(), device.clone());
        let more = Button::icon_only("all-controls", Icon::More, "All controls")
            .kind(Kind::Subtle)
            .small()
            .on_click(move |_, window, cx| controls::open(&all, window, cx));
        // Most of the time nobody needs it, and then it is only noise.
        let more =
            untouched(more).flex_none().mr(px(-6.)).opacity(0.).group_hover(key.clone(), |this| this.opacity(1.));
        let name = tile_name(device.name.clone(), Some(more.into_any_element()), cx);
        let is_lit = device.is_on == Some(true) && device.reachable && !signs::rests(&device);
        let light = div().absolute().inset_0().rounded(TILE_RADIUS).bg(signs::tint(&device, &style).opacity(0.14));
        let light = light.shown(SharedString::from(format!("{key} lit")), is_lit);
        let said = format!("{}. {}", device.name, house::how(&device, region()));
        let use_it = move |_: &ClickEvent, window: &mut Window, cx: &mut App| match house::by_click(&clicked) {
            Some(command) if clicked.reachable => act(&clicked, command, window, cx),
            _ => controls::open(&clicked, window, cx),
        };
        let tile = HomeTile::new(key.clone(), said, use_it).child(light).child(name).child(row);
        let tile = match graph_below {
            Some(graph) => tile.child(div().flex_none().pt(GAP).child(graph)),
            None => tile,
        };
        div().size_full().group(key).child(tile)
    }
}
