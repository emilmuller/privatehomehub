//! The floors and rooms of the home: the window where people name and sort them, and what the menu of a room does.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, DragMoveEvent, ElementId, Entity, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Subscription, Window, WindowId, div, px,
};
use hub_app::{Account, AskHub, ask_hub, can_restore, can_undo, did_not_work, words::many};
use hub_client::{
    Session,
    protocol::house::{ChangeDevice, ChangeFloor, ChangeRoom, Device, Floor, Layout, NewFloor, NewRoom, Room},
};
use hub_ui::{
    ActiveStyle, AskName, Button, Choice, Field, FormGroup, FormOption, Icon, Kind, OnGlass, Picked, StyledText,
    close_dialog, dialog_buttons, dialog_content, glass, high, in_order, open_dialog, open_menu, open_one_beside,
};
use hub_views::house::{Over, arranged, dragged, groups, ideas, name_of_thing, place_in, things};
use uuid::Uuid;

use crate::{
    add, heating,
    page::{self, sign_of},
    signs,
    state::House,
};

/// What a thing is called on the screen.
pub fn named(what: &str, id: Uuid) -> SharedString {
    format!("{what} {id}").into()
}

/// Over the rooms that are on no floor, if there are any floors.
pub const OTHER_ROOMS: &str = "Other rooms";
const NO_FLOOR: &str = "No floor";
const WIDTH: f32 = 460.;
/// With so many rooms, nobody needs ideas any more.
const ENOUGH: usize = 6;
/// From so many devices on, there is a field to find one.
const MANY: usize = 12;
const SEARCH: &str = "Search devices";

/// Whether this person can change which floors and rooms there are.
pub fn may_arrange(cx: &mut App) -> bool {
    add::may_add(cx) && House::of(cx).read(cx).has_layout()
}

/// Lets somebody choose the room of something new, as a line of a form. None if there are no rooms yet.
pub fn choice_of_room(
    layout: &Layout,
    now: Option<Uuid>,
    on_pick: impl Fn(Option<Uuid>, &mut Window, &mut App) + 'static,
) -> Option<Choice> {
    let (mut rooms, mut options) = (vec![None], vec![Picked::from("No room")]);
    for (floor, on) in groups(layout) {
        for (index, room) in on.into_iter().enumerate() {
            let option = Picked::from(room.name.clone());
            let heading = floor.map_or(OTHER_ROOMS, |floor| &floor.name).to_owned();
            let begins = index == 0 && !layout.floors.is_empty();
            options.push(if begins { option.heading(heading) } else { option });
            rooms.push(Some(room.id));
        }
    }
    let selected = rooms.iter().position(|room| *room == now);
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        on_pick(rooms.get(index).copied().flatten(), window, cx);
    };
    (!layout.rooms.is_empty()).then(|| Choice::new("room", options, selected).label("Room").on_pick(pick))
}

/// Opens the window with all floors and rooms, or the one that is open already.
pub fn open(window: &mut Window, cx: &mut App) {
    open_one_beside("rooms-and-floors", "Rooms and floors", px(WIDTH), |_, cx| cx.new(Arrange::new), window, cx);
}

// What people do with one of them

/// Asks for the name of a new room and its floor, which is `floor` at first. Afterwards, somebody sees the page of the room
/// if they want to `go` there, where they choose what is in it.
pub fn new_room(floor: Option<Uuid>, go: bool, window: &mut Window, cx: &mut App) {
    let layout = House::of(cx).read(cx).layout();
    // The highest one is on top, as everywhere.
    let floors: Vec<Option<Uuid>> = layout.floors.iter().rev().map(|floor| Some(floor.id)).chain([None]).collect();
    let names = layout.floors.iter().rev().map(|floor| Picked::from(floor.name.clone()));
    let names: Vec<Picked> = names.chain([NO_FLOOR.into()]).collect();
    let selected = floors.iter().position(|one| *one == floor).unwrap_or(floors.len() - 1);
    let chosen = Rc::new(Cell::new(floors[selected]));
    let on_pick = {
        let (chosen, floors) = (chosen.clone(), floors.clone());
        move |index: usize| chosen.set(floors.get(index).copied().flatten())
    };
    let make = move |name: String, cx: &mut App| {
        let new = NewRoom { name, floor: chosen.get() };
        ask_hub(async move |session: Session| session.add_room(&new).await, cx)
    };
    let then = move |room: Room, _: &mut Window, cx: &mut App| {
        can_undo_new(room.id, cx);
        if go {
            page::show_room(room.id, cx);
        }
    };
    let ask = AskName::new("New room", "Name", "Create");
    let ask = if layout.floors.is_empty() { ask } else { ask.choice("Floor", names, selected, on_pick) };
    ask.ask(make, then, window, cx);
}

/// Lets Ctrl+Z remove a room that somebody has just added.
fn can_undo_new(room: Uuid, cx: &mut App) {
    can_undo(async move |session| session.remove_room(room).await.map(drop), cx);
}

/// Lets Ctrl+Z change a room back.
fn can_undo_change(room: Uuid, before: ChangeRoom, cx: &mut App) {
    can_undo(async move |session| session.change_room(room, &before).await.map(drop), cx);
}

fn can_undo_floor(floor: Uuid, before: ChangeFloor, cx: &mut App) {
    can_undo(async move |session| session.change_floor(floor, &before).await.map(drop), cx);
}

/// What puts a room somewhere.
fn to_place((floor, at): (Option<Uuid>, usize)) -> ChangeRoom {
    ChangeRoom { name: None, floor: Some(floor), at: Some(at) }
}

/// If `room` says so, that room goes there at once.
fn new_floor(room: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let layout = House::of(cx).read(cx).layout();
    let before = room.and_then(|room| Some((room, to_place(place_in(&layout, room)?))));
    let make = move |name: String, cx: &mut App| {
        let make = async move |session: Session| {
            let floor = session.add_floor(&NewFloor { name, at: None }).await?;
            if let Some(room) = room {
                let change = ChangeRoom { floor: Some(Some(floor.id)), ..ChangeRoom::default() };
                session.change_room(room, &change).await?;
            }
            Ok(floor.id)
        };
        ask_hub(make, cx)
    };
    let then = move |floor: Uuid, _: &mut Window, cx: &mut App| {
        let before = before.clone();
        let back = async move |session: Session| {
            if let Some((room, before)) = before {
                session.change_room(room, &before).await?;
            }
            session.remove_floor(floor).await.map(drop)
        };
        can_undo(back, cx);
    };
    AskName::new("New floor", "Name, such as “Upstairs”", "Create").ask(make, then, window, cx);
}

fn rename_room(room: &Room, window: &mut Window, cx: &mut App) {
    let id = room.id;
    let rename = move |name: String, cx: &mut App| {
        let change = ChangeRoom { name: Some(name), ..ChangeRoom::default() };
        ask_hub(async move |session: Session| session.change_room(id, &change).await, cx)
    };
    let before = ChangeRoom { name: Some(room.name.clone()), ..ChangeRoom::default() };
    let then = move |_: Room, _: &mut Window, cx: &mut App| can_undo_change(id, before.clone(), cx);
    AskName::new("Rename room", "Name", "Rename").now(room.name.clone()).ask(rename, then, window, cx);
}

fn rename_floor(floor: &Floor, window: &mut Window, cx: &mut App) {
    let id = floor.id;
    let rename = move |name: String, cx: &mut App| {
        let change = ChangeFloor { name: Some(name), at: None };
        ask_hub(async move |session: Session| session.change_floor(id, &change).await, cx)
    };
    let before = ChangeFloor { name: Some(floor.name.clone()), at: None };
    let then = move |_: Floor, _: &mut Window, cx: &mut App| can_undo_floor(id, before.clone(), cx);
    AskName::new("Rename floor", "Name", "Rename").now(floor.name.clone()).ask(rename, then, window, cx);
}

fn remove_room(id: Uuid, cx: &mut App) {
    House::of(cx).update(cx, |_, cx| {
        let session = Account::session(cx);
        cx.ask(async move { session.remove_room(id).await }, |_, answer, cx| match answer {
            Ok(deleted) => can_restore("Room removed. Its devices are still there", deleted.change, cx),
            Err(error) => did_not_work("Couldn't remove the room.", &error, cx),
        })
        .detach();
    });
}

fn remove_floor(id: Uuid, cx: &mut App) {
    House::of(cx).update(cx, |_, cx| {
        let session = Account::session(cx);
        cx.ask(async move { session.remove_floor(id).await }, |_, answer, cx| match answer {
            Ok(deleted) => can_restore("Floor removed. Its rooms are still there", deleted.change, cx),
            Err(error) => did_not_work("Couldn't remove the floor.", &error, cx),
        })
        .detach();
    });
}

/// Puts a room somewhere else. Everybody here sees it at once, and as it was if that doesn't work.
fn put(room: Uuid, floor: Option<Uuid>, at: usize, cx: &mut App) {
    House::of(cx).update(cx, |house, cx| {
        let before = house.layout();
        let Some(from) = place_in(&before, room).filter(|from| *from != (floor, at)) else { return };
        house.expects(arranged(&before, room, floor, at), cx);
        let session = Account::session(cx);
        let change = to_place((floor, at));
        cx.ask(async move { session.change_room(room, &change).await }, move |house, answer, cx| match answer {
            Ok(_) => can_undo_change(room, to_place(from), cx),
            Err(error) => {
                house.expects(before, cx);
                did_not_work("Couldn't move the room.", &error, cx);
            }
        })
        .detach();
    });
}

/// `at` counts from the lowest.
fn put_floor(id: Uuid, at: usize, cx: &mut App) {
    House::of(cx).update(cx, |house, cx| {
        let before = house.layout();
        let mut after = before.clone();
        let Some(now) = after.floors.iter().position(|floor| floor.id == id) else { return };
        let floor = after.floors.remove(now);
        after.floors.insert(at.min(after.floors.len()), floor);
        house.expects(after, cx);
        let session = Account::session(cx);
        let change = ChangeFloor { name: None, at: Some(at) };
        cx.ask(async move { session.change_floor(id, &change).await }, move |house, answer, cx| match answer {
            Ok(_) => can_undo_floor(id, ChangeFloor { name: None, at: Some(now) }, cx),
            Err(error) => {
                house.expects(before, cx);
                did_not_work("Couldn't move the floor.", &error, cx);
            }
        })
        .detach();
    });
}

type Does = Box<dyn Fn(&mut Window, &mut App)>;

/// Everything that can be done with a room, wherever it is on the screen.
pub fn room_menu(id: Uuid, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    menu_of(id, false, place, window, cx);
}

/// In the window with all rooms, they can be sorted. Everywhere else the menu leads there.
fn menu_of(id: Uuid, is_sorting: bool, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let layout = House::of(cx).read(cx).layout();
    let Some(room) = layout.room(id).cloned() else { return };
    let mut options: Vec<(Picked, Does)> = Vec::new();
    let named = room.clone();
    options.push((
        Picked::from("Add devices").icon(Icon::Add),
        Box::new(move |window, cx| choose_devices(&named, window, cx)),
    ));
    if heating::may_set(cx) {
        let is_there = House::of(cx).read(cx).heating(id).is_some();
        let words = if is_there { "Edit heating and cooling" } else { "Set up heating and cooling" };
        options.push((
            Picked::from(words).icon(Icon::Named("thermostat")),
            Box::new(move |window, cx| heating::open(id, None, window, cx)),
        ));
    }
    if may_arrange(cx) {
        let (named, moved) = (room.clone(), room.clone());
        options.push((
            Picked::from("Rename").icon(Icon::Named("rename")).divided(),
            Box::new(move |window, cx| rename_room(&named, window, cx)),
        ));
        options.push((
            Picked::from("Move to another floor").icon(Icon::Named("move")),
            Box::new(move |window, cx| ask_floor(&moved, place, window, cx)),
        ));
        if is_sorting {
            let (floor, at) = place_in(&layout, id).unwrap_or_default();
            if at > 0 {
                let up = Picked::from("Move up").icon(Icon::ChevronUp);
                options.push((up, Box::new(move |_, cx| put(id, floor, at - 1, cx))));
            }
            if at + 1 < layout.on(floor).count() {
                let down = Picked::from("Move down").icon(Icon::ChevronDown);
                options.push((down, Box::new(move |_, cx| put(id, floor, at + 1, cx))));
            }
        } else {
            options.push((Picked::from("Edit rooms and floors").icon(Icon::Edit), Box::new(open)));
        }
        let remove = Picked::from("Remove room").icon(Icon::Delete).divided();
        options.push((remove, Box::new(move |_, cx| remove_room(id, cx))));
    }
    show(options, place, window, cx);
}

/// The same for a floor. Only adults can change one.
pub fn floor_menu(id: Uuid, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    menu_of_floor(id, false, place, window, cx);
}

fn menu_of_floor(id: Uuid, is_sorting: bool, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let layout = House::of(cx).read(cx).layout();
    let Some(at) = layout.floors.iter().position(|floor| floor.id == id) else { return };
    if !may_arrange(cx) {
        return;
    }
    let floor = layout.floors[at].clone();
    let mut options: Vec<(Picked, Does)> = vec![
        (
            Picked::from("Rename").icon(Icon::Named("rename")),
            Box::new(move |window, cx| rename_floor(&floor, window, cx)),
        ),
        (
            Picked::from("New room").icon(Icon::Add),
            Box::new(move |window, cx| new_room(Some(id), !is_sorting, window, cx)),
        ),
    ];
    // The highest one is on top.
    if at + 1 < layout.floors.len() {
        let up = Picked::from("Move up").icon(Icon::ChevronUp);
        options.push((up, Box::new(move |_, cx| put_floor(id, at + 1, cx))));
    }
    if at > 0 {
        let down = Picked::from("Move down").icon(Icon::ChevronDown);
        options.push((down, Box::new(move |_, cx| put_floor(id, at - 1, cx))));
    }
    let remove = Picked::from("Remove floor").icon(Icon::Delete).divided();
    options.push((remove, Box::new(move |_, cx| remove_floor(id, cx))));
    show(options, place, window, cx);
}

fn show(options: Vec<(Picked, Does)>, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let (options, does): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(does) = does.get(index) {
            does(window, cx);
        }
    };
    open_menu(place, options, pick, window, cx);
}

/// On which floor a room is.
fn ask_floor(room: &Room, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let (id, now) = (room.id, room.floor);
    let layout = House::of(cx).read(cx).layout();
    let mut options: Vec<(Picked, Does)> = Vec::new();
    let mut to = |words: String, floor: Option<Uuid>| {
        let last = layout.on(floor).filter(|other| other.id != id).count();
        let does = move |_: &mut Window, cx: &mut App| {
            if floor != now {
                put(id, floor, last, cx);
            }
        };
        options.push((Picked::from(words).chosen(floor == now), Box::new(does)));
    };
    for floor in layout.floors.iter().rev() {
        to(floor.name.clone(), Some(floor.id));
    }
    if !layout.floors.is_empty() {
        to(NO_FLOOR.into(), None);
    }
    let new = Picked::from("New floor").icon(Icon::Add);
    let new = if options.is_empty() { new } else { new.divided() };
    options.push((new, Box::new(move |window, cx| new_floor(Some(id), window, cx))));
    // The menu before it is still closing.
    window.defer(cx, move |window, cx| show(options, place, window, cx));
}

// The window with all of them

/// A room on its way to another place.
struct Dragged {
    id: Uuid,
    name: SharedString,
    window: Option<WindowId>,
}

impl Render for Dragged {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        // Over other windows it would only be in the way.
        if self.window != Some(window.window_handle().window_id()) {
            return div();
        }
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(36.))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .on_glass(glass(style.metrics.control_radius).high(1.6))
            .font_family(style.text_font.clone())
            .text_strong(&style)
            .text_color(style.colors.text)
            .child(sign_of(&self.name).size(px(18.)).text_color(style.colors.accent_sign))
            .child(self.name.clone())
    }
}

struct Arrange {
    house: Entity<House>,
    /// How it would be if somebody dropped the room now that they drag.
    dragged: Option<(Uuid, Layout)>,
}

impl Arrange {
    fn new(cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        Self { house, dragged: None }
    }

    fn layout(&self, cx: &App) -> Layout {
        self.dragged.as_ref().map_or_else(|| self.house.read(cx).layout(), |(_, layout)| layout.clone())
    }

    fn dragged_over(&mut self, id: Uuid, over: Over, cx: &mut Context<Self>) {
        let layout = dragged(&self.layout(cx), id, over);
        if self.dragged.as_ref().is_none_or(|(_, before)| *before != layout) {
            self.dragged = Some((id, layout));
            cx.notify();
        }
    }

    fn dropped(&mut self, cx: &mut Context<Self>) {
        if let Some((id, layout)) = self.dragged.take() {
            if let Some((floor, at)) = place_in(&layout, id) {
                put(id, floor, at, cx);
            }
            cx.notify();
        }
    }

    /// Something that a room can be dragged over.
    fn takes<E: InteractiveElement>(&self, line: E, over: Over, cx: &mut Context<Self>) -> E {
        line.on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
            if event.bounds.contains(&event.event.position) {
                this.dragged_over(event.drag(cx).id, over, cx);
            }
        }))
    }

    /// The name of a floor, or of what is on none.
    fn heading(&self, floor: Option<&Floor>, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = floor.map(|floor| floor.id);
        let name = floor.map_or_else(|| OTHER_ROOMS.into(), |floor| SharedString::from(floor.name.clone()));
        let key = |what: &str| SharedString::from(format!("{what} {id:?}"));
        let more = id.map(|id| {
            let more = Button::icon_only(key("more"), Icon::More, format!("Options for {name}")).kind(Kind::Subtle);
            more.on_click(move |event, window, cx| menu_of_floor(id, true, event.position(), window, cx))
        });
        // The buttons stand below each other, with and without a menu.
        let end = div().flex_none().min_w(style.metrics.control_height).children(more);
        let new = Button::icon_only(key("new"), Icon::Add, format!("New room in {name}")).kind(Kind::Subtle);
        let new = new.on_click(move |_, window, cx| new_room(id, false, window, cx));
        let line = div()
            .id(key("floor"))
            .flex()
            .items_center()
            .gap(px(4.))
            .h(high(36.))
            .when(!is_first, |this| this.mt(px(10.)))
            .px(px(8.))
            .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(name))
            .child(new)
            .child(end)
            .when_some(id, |this, id| {
                this.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    menu_of_floor(id, true, event.position, window, cx);
                })
            });
        self.takes(line, Over::Floor(id), cx).into_any_element()
    }

    fn line(&self, room: &Room, devices: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let (id, name) = (room.id, SharedString::from(room.name.clone()));
        let is_dragged = self.dragged.as_ref().is_some_and(|(dragged, _)| *dragged == id) && cx.has_active_drag();
        let more = Button::icon_only(named("more", id), Icon::More, format!("Options for {name}")).kind(Kind::Subtle);
        let more = more.on_click(move |event, window, cx| menu_of(id, true, event.position(), window, cx));
        let has = (devices > 0).then(|| many(devices, "device", "devices"));
        let handle = Icon::Named("move").size(px(16.)).text_color(c.text_tertiary);
        let line = div()
            .id(named("room", id))
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(40.))
            .px(px(8.))
            .rounded(style.metrics.control_radius)
            .cursor_grab()
            .map(|this| if is_dragged { this.bg(c.selected) } else { this.hover(|this| this.bg(c.subtle_hover)) })
            .on_drag(Dragged { id, name: name.clone(), window: None }, |dragged, _, window, cx| {
                let (id, name) = (dragged.id, dragged.name.clone());
                let window = Some(window.window_handle().window_id());
                cx.new(|_| Dragged { id, name, window })
            })
            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                menu_of(id, true, event.position, window, cx);
            })
            .child(handle.flex_none())
            .child(sign_of(&name).size(px(18.)).flex_none().text_color(c.accent_sign))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(name))
            .children(has.map(|has| div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(has)))
            .child(more);
        self.takes(line, Over::Room(id), cx).into_any_element()
    }

    /// Rooms that most homes have, to add with one click.
    fn ideas(&self, layout: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        if layout.rooms.len() >= ENOUGH || !layout.floors.is_empty() {
            return None;
        }
        let style = cx.style();
        let ideas = ideas(layout).into_iter().map(|name| {
            Button::new(SharedString::from(format!("idea {name}")), name).icon(Icon::Add).small().on_click(cx.listener(
                move |_, _, _, cx| {
                    let session = Account::session(cx);
                    let new = NewRoom { name: name.into(), floor: None };
                    cx.ask(async move { session.add_room(&new).await }, |_, answer, cx| match answer {
                        Ok(room) => can_undo_new(room.id, cx),
                        Err(error) => did_not_work("Couldn't add the room.", &error, cx),
                    })
                    .detach();
                },
            ))
        });
        let ideas = div().flex().flex_wrap().gap(px(6.)).children(ideas.collect::<Vec<_>>());
        let label = div().text_caption(&style).child("Suggestions");
        Some(div().pt(px(10.)).flex().flex_col().gap(px(8.)).child(label).child(ideas).into_any_element())
    }
}

impl Render for Arrange {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Dropped where nothing takes it.
        if self.dragged.is_some() && !cx.has_active_drag() {
            self.dropped(cx);
        }
        let style = cx.style();
        let layout = self.layout(cx);
        let mut devices: HashMap<Uuid, usize> = HashMap::new();
        let all = self.house.read(cx).devices().unwrap_or_default();
        things(&all).iter().filter_map(|device| device.room_id).for_each(|room| *devices.entry(room).or_default() += 1);
        let mut lines: Vec<(ElementId, AnyElement)> = Vec::new();
        for (floor, rooms) in groups(&layout) {
            if !layout.floors.is_empty() {
                let key = SharedString::from(format!("floor {:?}", floor.map(|floor| floor.id)));
                lines.push((key.into(), self.heading(floor, lines.is_empty(), cx)));
            }
            for room in rooms {
                let count = devices.get(&room.id).copied().unwrap_or_default();
                lines.push((named("line", room.id).into(), self.line(room, count, cx)));
            }
        }
        let is_empty = lines.is_empty();
        let empty = is_empty.then(|| {
            let words = "Add the rooms of your home, and then the devices that are in them. Floors are optional.";
            div().text_body(&style).text_color(style.colors.text_secondary).child(words)
        });
        let content = div()
            .id("arrange")
            .flex()
            .flex_col()
            .on_drop(cx.listener(|this, _: &Dragged, _, cx| this.dropped(cx)))
            .children(empty)
            .child(in_order("rooms", px(0.), lines))
            .children(self.ideas(&layout, cx));
        let room = Button::new("new-room", "New room").icon(Icon::Add).kind(Kind::Subtle);
        let floor = Button::new("new-floor", "New floor").icon(Icon::Add).kind(Kind::Subtle);
        let new = div()
            .flex()
            .gap(px(4.))
            .child(room.on_click(|_, window, cx| new_room(None, false, window, cx)))
            .child(floor.on_click(|_, window, cx| new_floor(None, window, cx)));
        let done = Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx));
        div().flex().flex_col().gap(px(8.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            done,
            div(),
            Some(new.into_any_element()),
            cx,
        ))
    }
}

// Which devices are in a room

/// Asks which devices are in a room.
pub fn choose_devices(room: &Room, window: &mut Window, cx: &mut App) {
    let room = room.clone();
    let title = format!("Devices in {}", room.name);
    open_dialog(title, px(WIDTH), move |window, cx| cx.new(|cx| Choose::new(room, window, cx)), window, cx);
}

struct Choose {
    house: Entity<House>,
    room: Room,
    /// What is different from how it was when the window opened.
    chosen: HashMap<Uuid, bool>,
    search: Entity<InputState>,
    _typing: Subscription,
}

impl Choose {
    fn new(room: Room, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(SEARCH));
        let _typing = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self { house, room, chosen: HashMap::new(), search, _typing }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Room { id, name, .. } = &self.room;
        let all = self.house.read(cx).devices().unwrap_or_default();
        let now = |device: Uuid| all.iter().find(|one| one.id == device).and_then(|one| one.room_id) == Some(*id);
        let different = self.chosen.drain().filter(|(device, is_here)| now(*device) != *is_here);
        let changes = different.map(|(device, is_here)| match is_here {
            true => (device, ChangeDevice { room: Some(name.clone()), room_id: Some(*id), ..ChangeDevice::default() }),
            false => (device, ChangeDevice { room: Some(String::new()), ..ChangeDevice::default() }),
        });
        let changes = changes.collect();
        self.house.update(cx, |house, cx| house.change_all(changes, cx));
        close_dialog(window, cx);
    }

    fn line(&self, device: &Device, name: &str, elsewhere: Option<String>, cx: &mut Context<Self>) -> FormOption {
        let id = device.id;
        let is_chosen = self.chosen.get(&id).copied().unwrap_or(device.room_id == Some(self.room.id));
        let option = FormOption::new(named("device", id), name.to_owned())
            .picture(signs::icon(device).size(px(20.)).flex_none())
            .ticked(is_chosen)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.chosen.insert(id, !is_chosen);
                cx.notify();
            }));
        match elsewhere {
            Some(room) => option.text(room),
            None => option,
        }
    }
}

impl Render for Choose {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let house = self.house.read(cx);
        let (all, layout) = (house.devices().unwrap_or_default(), house.layout());
        let (parts, all) = (&all, things(&all));
        let asked = self.search.read(cx).value().to_lowercase();
        let place = |device: &Device| device.room_id.and_then(|id| layout.room(id)).map(|room| layout.full_name(room));
        let is_found = |device: &Device| {
            // Somebody may look for what it measures.
            let inside = device.details.inside;
            let is_part = |other: &&Device| inside.is_some() && other.details.inside == inside;
            let mut text = format!("{} {}", device.name, place(device).unwrap_or_default());
            parts.iter().filter(is_part).for_each(|part| text.extend([" ", &part.name]));
            let text = text.to_lowercase();
            asked.split_whitespace().all(|word| text.contains(word))
        };
        let (mut here, mut nowhere, mut elsewhere) = (Vec::new(), Vec::new(), Vec::new());
        for device in all.iter().filter(|device| is_found(device)) {
            let name = name_of_thing(device, parts);
            match place(device) {
                Some(_) if device.room_id == Some(self.room.id) => here.push(self.line(device, name, None, cx)),
                Some(room) => elsewhere.push(self.line(device, name, Some(room), cx)),
                None => nowhere.push(self.line(device, name, None, cx)),
            }
        }
        let groups = [(None, here), (Some("Not in a room"), nowhere), (Some("In other rooms"), elsewhere)];
        let groups = groups.into_iter().filter(|(_, lines)| !lines.is_empty()).map(|(title, lines)| {
            let group = FormGroup::new().children(lines);
            match title {
                Some(title) => group.title(title),
                None => group,
            }
        });
        let groups: Vec<_> = groups.collect();
        let empty = groups.is_empty().then(|| {
            let style = cx.style();
            div().text_body(&style).text_color(style.colors.text_secondary).child("No devices found")
        });
        let search = (all.len() > MANY).then(|| Field::new(&self.search, SEARCH).bare().icon(Icon::Search));
        let content = div().flex().flex_col().gap(px(18.)).children(empty).children(groups);
        let is_same = self.chosen.iter().all(|(id, is_here)| {
            all.iter().any(|device| device.id == *id && (device.room_id == Some(self.room.id)) == *is_here)
        });
        let save = Button::new("save", "Save").primary().needs(is_same.then_some("Select a device"));
        let save = save.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(search)
            .child(dialog_content(content, window, cx))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
