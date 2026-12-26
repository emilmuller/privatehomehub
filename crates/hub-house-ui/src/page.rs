//! The page with the whole house: what is worth knowing, what sets many things at once, and then room by room.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, MouseButton, Pixels, Role, SharedString, Task,
    Window, div, px,
};
use hub_app::{Account, Hit, Loaded, could_not_load, go_to, keep_in};
use hub_client::protocol::house::{Device, DeviceKind};
use hub_ui::{
    ActiveStyle, AfterClick, AppIcon, Button, Cheer, Edge, Icon, Kind, ListKey, ListKeys, Picture, Reachable, Scrolls,
    Side, StyledText, Toolbar, Tools, Turn, cheer, fitting_icon, high, list_room, motion::Rise, page_width, paper,
    progress_ring, screen, side, side_heading, side_icon, side_item, side_title, smooth, wide, with_list,
};

use crate::{
    HOUSE, PLUGINS, controls,
    notes::{Note, Weight, notes, warmth},
    state::{House, act},
    tile::{Tiles, menu},
    words,
};

const LIST: &str = "house-rooms-list";
const WIDE: f32 = 210.;
/// The page does not get wider than this.
const WIDEST: f32 = 1180.;
/// Between two small rooms that share a line.
const BETWEEN: f32 = 28.;
/// From this many devices without a room on, it is work to sort them.
const MANY: usize = 4;

/// What stands under each other for one room, or for everything that is in none.
struct Room<'a> {
    name: Option<&'a str>,
    scenes: Vec<&'a Device>,
    /// What can be used.
    tiles: Vec<&'a Device>,
    /// What can only be looked at.
    readings: Vec<&'a Device>,
    /// Both, of what nobody looks for.
    more: Vec<&'a Device>,
    warmth: Option<(f64, String)>,
}

/// The room with the most in it first, and what is in none of them at the end.
fn rooms(all: &[Device], with_hidden: bool) -> Vec<Room<'_>> {
    let shown: Vec<&Device> = all.iter().filter(|device| with_hidden || !device.hidden).collect();
    let mut names: Vec<Option<&str>> = shown.iter().map(|device| device.room.as_deref()).collect();
    names.sort_by_key(|name| (name.is_none(), name.map(str::to_lowercase)));
    names.dedup();
    let room = |name: Option<&'_ str>| {
        let here: Vec<&Device> = shown.iter().copied().filter(|device| device.room.as_deref() == name).collect();
        let of = |wanted: &dyn Fn(&Device) -> bool| -> Vec<&Device> {
            let mut some: Vec<&Device> = here.iter().copied().filter(|device| wanted(device)).collect();
            some.sort_by_key(|device| (device.kind, device.name.to_lowercase()));
            some
        };
        let is_scene = |device: &Device| device.kind == DeviceKind::Scene;
        Room {
            scenes: of(&|device| !device.minor && is_scene(device)),
            tiles: of(&|device| !device.minor && !is_scene(device) && !device.can.is_empty()),
            readings: of(&|device| !device.minor && !is_scene(device) && device.can.is_empty()),
            more: of(&|device| device.minor),
            warmth: name.and_then(|_| warmth(&here)),
            name: None,
        }
    };
    let mut rooms: Vec<_> = names.into_iter().map(|name| Room { name, ..room(name) }).collect();
    rooms.sort_by_key(|room| (room.name.is_none(), std::cmp::Reverse(room.tiles.len())));
    rooms
}

/// What a room looks like in the list. Many of them are the name of an icon.
fn sign_of(room: &str) -> Icon {
    let words = room.to_lowercase();
    // “Living room” first, and then “living” and “room”.
    let whole = words.replace(' ', "-");
    std::iter::once(whole.as_str()).chain(words.split_whitespace()).find_map(Icon::named).unwrap_or(Icon::Named("door"))
}

pub struct HousePage {
    house: Entity<House>,
    /// None for all of them.
    room: Option<String>,
    with_hidden: bool,
    /// Where somebody wanted to see the rest too.
    unfolded: HashSet<Option<String>>,
    keys: ListKeys,
}

impl HousePage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| {
            let house = House::of(cx);
            cx.observe(&house, |_, _, cx| cx.notify()).detach();
            let keys = ListKeys::new(cx);
            keys.focus(window, cx);
            Self { house, room: None, with_hidden: false, unfolded: HashSet::new(), keys }
        })
    }

    fn go(&mut self, room: Option<String>, cx: &mut Context<Self>) {
        self.room = room;
        self.keys.reveal();
        cx.notify();
    }

    fn list(&self, rooms: &[Room<'_>], hidden: usize, window: &Window, cx: &mut Context<Self>) -> Side {
        const ALL: &str = "All devices";
        let all = self
            .keys
            .item("everything", Icon::Named("smart-home"), ALL, self.room.is_none(), cx)
            .on_click(cx.listener(|this, _, _, cx| this.go(None, cx)));
        let named =
            rooms.iter().filter_map(|room| room.name).map(|name| (Some(name.to_owned()), name.to_owned().into()));
        let rows = std::iter::once((None, ALL.into())).chain(named).collect();
        let on_key = cx.listener(|this, key: &ListKey<Option<String>>, window, cx| match key {
            ListKey::Select(room) => this.go(room.clone(), cx),
            // On to the devices.
            ListKey::Open(_) => window.focus_next(cx),
            _ => {}
        });
        let items =
            rooms.iter().filter_map(|room| Some((room.name?, room))).enumerate().map(|(index, (name, room))| {
                let count = room.warmth.as_ref().map(|(value, unit)| words::measure(*value, Some(unit)).into());
                let to = name.to_owned();
                let is_here = self.room.as_deref() == Some(name);
                let front = side_icon(sign_of(name), cx);
                self.keys
                    .item_with(("room", index), front, name.to_owned(), count, is_here, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Some(to.clone()), cx)))
            });
        let items: Vec<_> = items.collect();
        let has_rooms = !items.is_empty();
        let show = (hidden > 0).then(|| {
            let (icon, words) = match self.with_hidden {
                true => (Icon::Named("eye-off"), "Hide hidden devices".to_owned()),
                false => (Icon::Eye, format!("Show {hidden} hidden")),
            };
            side_item("hidden", icon, words, None, false, cx).on_click(cx.listener(|this, _, _, cx| {
                this.with_hidden = !this.with_hidden;
                cx.notify();
            }))
        });
        let content =
            div().size_full().flex().flex_col().child(side_title(HOUSE.name, Tools::new(), window, cx)).child(
                self.keys
                    .over(div(), rows, Some(&self.room), move |key, window, cx| on_key(&key, window, cx), cx)
                    .id("house-rooms")
                    .track_scroll(self.keys.scroll())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .scrolls()
                    .gap(px(1.))
                    .px(px(8.))
                    .pb(px(12.))
                    .child(all)
                    .when(has_rooms, |this| this.child(side_heading("Rooms", cx)))
                    .children(items)
                    .child(div().flex_1())
                    .children(show),
            );
        side(LIST, Edge::Left, WIDE, content, cx)
    }

    fn room(&self, room: &Room<'_>, turn: usize, is_alone: bool, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let owned = room.name.map(str::to_owned);
        let key: SharedString = room.name.map_or_else(|| "elsewhere".into(), |name| format!("room {name}").into());
        let lamps: Vec<Device> = room
            .tiles
            .iter()
            .filter(|device| device.kind == DeviceKind::Light && device.is_on == Some(true) && device.can("off"))
            .map(|device| (*device).clone())
            .collect();
        // In the room itself, it says so at the top.
        let off = (!lamps.is_empty() && !is_alone).then(|| {
            Button::new(SharedString::from(format!("{key} off")), "Turn off lights")
                .icon(Icon::Power)
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| {
                    for lamp in &lamps {
                        act(lamp, hub_client::protocol::house::Command::new("off"), window, cx);
                    }
                })
        });
        // Names often tell where something is, and nobody likes to sort eighty devices.
        let sorts = (room.name.is_none() && room.tiles.len() >= MANY).then(|| {
            let ask = |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let words =
                    "Some of our smart home devices aren't assigned to a room. Assign them based on their names.";
                hub_chat_ui::ask(words.into(), cx);
            };
            Button::new("sort", "Assign rooms with AI").icon(Icon::Assistant).kind(Kind::Subtle).on_click(ask)
        });
        // In the room itself, the page has its name.
        let name = (!is_alone).then(|| {
            let words = room.name.map_or_else(|| "Other devices".to_owned(), str::to_owned);
            let to = owned.clone();
            let name = div().text_subtitle(&style).truncate().child(words);
            match to {
                Some(to) => div()
                    .id(SharedString::from(format!("{key} name")))
                    .role(gpui_kit::Role::Link)
                    .min_w_0()
                    .hover(|this| this.opacity(0.75))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Some(to.clone()), cx)))
                    .child(name)
                    .into_any_element(),
                None => name.into_any_element(),
            }
        });
        let has_heading = name.is_some() || off.is_some();
        let warm = room.warmth.as_ref().filter(|_| !is_alone);
        let warm = warm.map(|(value, unit)| words::measure(*value, Some(unit)));
        let heading = has_heading.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .min_h(style.metrics.control_height)
                .children(name)
                .children(warm.map(|warm| div().flex_none().text_body(&style).text_color(c.text_secondary).child(warm)))
                .child(div().flex_1())
                .children(sorts)
                .children(off)
        });
        let of = |devices: &[&Device]| -> Vec<Device> { devices.iter().map(|device| (*device).clone()).collect() };
        let is_open = self.unfolded.contains(&owned) || (room.tiles.is_empty() && room.readings.is_empty());
        let (usable, others): (Vec<&Device>, Vec<&Device>) =
            room.more.iter().partition(|device| !device.can.is_empty());
        let more = (!room.more.is_empty()).then(|| {
            let words = if is_open { "Show less".to_owned() } else { format!("{} more", room.more.len()) };
            Button::new(SharedString::from(format!("{key} more")), words).unfolds(is_open).kind(Kind::Subtle).on_click(
                cx.listener(move |this, _, _, cx| {
                    if !this.unfolded.remove(&owned) {
                        this.unfolded.insert(owned.clone());
                    }
                    cx.notify();
                }),
            )
        });
        let rest = is_open.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .when(!usable.is_empty(), |this| {
                    this.child(Tiles::new(format!("{key} rest"), of(&usable)).as_wide_as(width))
                })
                .children(readings(&key, &others, cx))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(heading)
            .children(readings(&key, &room.readings, cx))
            // Those that belong to no room are at the top of the page.
            .children(room.name.and_then(|_| scenes(&room.scenes)))
            .when(!room.tiles.is_empty(), |this| this.child(Tiles::new(key.clone(), of(&room.tiles)).as_wide_as(width)))
            .child(smooth(SharedString::from(format!("{key} unfolds"))).in_gap(px(10.)).children(rest))
            .children(more.map(|more| div().flex().child(more)))
            .rise(SharedString::from(format!("{key} rises")), turn)
            .into_any_element()
    }
}

/// What is measured, in one line as long as there is room.
fn readings(key: &str, devices: &[&Device], cx: &App) -> Option<Div> {
    let style = cx.style();
    let c = style.colors.clone();
    let chips = devices.iter().enumerate().map(|(index, device)| {
        // Something moves, or stands open.
        let is_lively = device.is_on == Some(true) && device.reachable;
        let (of, menued) = ((*device).clone(), (*device).clone());
        div()
            .id(SharedString::from(format!("{key} reading {index}")))
            .role(gpui_kit::Role::Button)
            .aria_label(format!("{}. {}", device.name, words::how(device)))
            .relative()
            .flex()
            .flex_none()
            .max_w_full()
            .items_center()
            .gap(px(8.))
            .h(high(34.))
            .pl(px(10.))
            .pr(px(13.))
            .rounded_full()
            .hover(|this| this.bg(c.subtle_hover))
            .when(!device.reachable, |this| this.opacity(0.55))
            .on_click(move |_: &ClickEvent, window, cx| controls::open(&of, window, cx))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu(&menued, event.position, window, cx);
            })
            .child(paper(px(17.)))
            .child(words::icon(device).size(px(16.)).flex_none())
            .child(
                div()
                    .flex_none()
                    .text_strong(&style)
                    .when(is_lively, |this| this.text_color(c.accent_text))
                    .child(words::how(device)),
            )
            .child(div().min_w_0().truncate().text_caption(&style).child(device.name.clone()))
    });
    (!devices.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).children(chips))
}

/// What sets several things at once.
fn scenes(devices: &[&Device]) -> Option<Div> {
    let scenes = devices.iter().map(|device| Scene((*device).clone()));
    (!devices.is_empty()).then(|| div().flex().flex_wrap().gap(px(10.)).children(scenes))
}

/// One of them, with an icon that fits its name. Sparks say that it was done, because what it does can be in another room.
#[derive(IntoElement)]
struct Scene(Device);

impl RenderOnce for Scene {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const ICON: Pixels = px(34.);
        let Self(device) = self;
        let (style, id) = (cx.style(), SharedString::from(format!("scene {}", device.id)));
        let c = &style.colors;
        let done = window.use_keyed_state((ElementId::from(id.clone()), "done"), cx, |_, _| 0_usize);
        let guess = window
            .use_keyed_state((ElementId::from(id.clone()), "icon"), cx, |_, _| fitting_icon(&device.name, &[], None));
        let icon = match guess.read(cx) {
            Some(emoji) => Picture::new(emoji).size(px(19.)).into_any_element(),
            None => words::icon(&device).size(px(18.)).into_any_element(),
        };
        let icon = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ICON)
            .rounded_full()
            .bg(c.subtle_hover)
            .child(icon)
            .children(cheer(Cheer::Sparks(c.accent), *done.read(cx), ICON));
        let (name, reachable) = (device.name.clone(), device.reachable);
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .min_h(px(50.))
            .pl(px(8.))
            .pr(px(18.))
            .py(px(7.))
            .rounded(style.metrics.card_radius)
            .bg(c.card)
            .border_1()
            .border_color(c.card_border)
            .child(icon)
            .child(div().text_strong(&style).child(name))
            .map(|this| match reachable {
                false => this.opacity(0.5),
                true => this
                    .hover(|this| this.bg(c.subtle_hover).border_color(c.selected_border))
                    .active(|this| this.bg(c.subtle_pressed))
                    .reachable(cx)
                    .on_click(move |_, window, cx| {
                        if let Some(command) = words::by_click(&device) {
                            act(&device, command, window, cx);
                            done.update(cx, |done, _| *done += 1);
                        }
                    }),
            })
    }
}

/// What is worth knowing, with what can be done about it right there.
fn known(notes: Vec<Note>, all: &Rc<Vec<Device>>, cx: &App) -> Option<Div> {
    let style = cx.style();
    let c = style.colors.clone();
    if notes.is_empty() {
        return None;
    }
    let chips = notes.into_iter().enumerate().map(|(index, note)| {
        let devices: Vec<Device> = all.iter().filter(|device| note.devices.contains(&device.id)).cloned().collect();
        let first = devices.first().cloned();
        let act_on = note.act.map(|(label, command)| {
            Button::new(("do", index), label).kind(Kind::Subtle).on_click(move |_, window, cx| {
                cx.stop_propagation();
                for device in &devices {
                    act(device, command.clone(), window, cx);
                }
            })
        });
        let has_button = act_on.is_some();
        div()
            .id(("note", index))
            .role(gpui_kit::Role::Status)
            .aria_label(note.words.clone())
            .relative()
            .flex()
            .flex_none()
            .max_w_full()
            .items_center()
            .gap(px(10.))
            .h(high(44.))
            .pl(px(14.))
            .pr(px(if has_button { 6. } else { 16. }))
            .rounded(px(12.))
            .map(|this| match note.weight {
                Weight::Danger => this.bg(c.critical_background).border_1().border_color(c.critical.opacity(0.4)),
                Weight::Mind => this.bg(c.waiting_background).border_1().border_color(c.waiting.opacity(0.35)),
                Weight::Fine => this.child(paper(px(12.))),
            })
            // One thing leads to what it can do. Several are on the page anyway.
            .when_some(first.filter(|_| note.devices.len() == 1), |this, device| {
                this.on_click(move |_, window, cx| controls::open(&device, window, cx))
            })
            .child(note.icon.size(px(20.)).flex_none())
            .child(div().min_w_0().truncate().text_strong(&style).child(note.words))
            .children(act_on)
    });
    Some(div().flex().flex_wrap().gap(px(10.)).children(chips))
}

/// There is nothing to show before the owner of the hub has connected something.
fn nothing(cx: &App) -> AnyElement {
    let style = cx.style();
    let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
    let words = match is_in_charge {
        true => "Connect your lights, heating, locks and sensors to control them here.",
        false => "An administrator can connect lights, heating, locks and sensors.",
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(28.))
        .child(AppIcon::new(Icon::Named("smart-home"), px(72.)))
        .child(div().pt(px(8.)).text_title(&style).child("Set up your smart home"))
        .child(
            div().max_w(px(400.)).text_center().text_body(&style).text_color(style.colors.text_secondary).child(words),
        )
        .when(is_in_charge, |this| {
            let connect = Button::new("connect", "Add devices").primary().large();
            this.child(div().pt(px(12.)).child(connect.on_click(|_, _, cx| go_to(PLUGINS.id, cx))))
        })
        .rise("nothing", 0)
        .into_any_element()
}

impl Render for HousePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let house = self.house.read(cx);
        let Some(all) = house.devices().map(Rc::new) else {
            let shown = match house.loaded() {
                Loaded::Failed(words) => could_not_load("Couldn't load your devices", words.clone()),
                _ => progress_ring("loading", px(28.), cx).into_any_element(),
            };
            let shown = div().size_full().flex().justify_center().p(px(28.)).child(shown);
            return screen(Toolbar::new(HOUSE.name), shown, cx).into_any_element();
        };
        if all.is_empty() {
            return screen(Toolbar::new(HOUSE.name), nothing(cx), cx).into_any_element();
        }
        let hidden = all.iter().filter(|device| device.hidden).count();
        let rooms = rooms(&all, self.with_hidden);
        // A room can go away while somebody looks at it, and then this is the whole house again.
        let here = self.room.clone().filter(|here| rooms.iter().any(|room| room.name == Some(here)));
        let turn = Turn::to("here", here, window, cx);
        let page = turn.draw(|here| self.page_of(here.as_deref(), &all, &rooms, window, cx));
        let list = self.list(&rooms, hidden, window, cx);
        with_list(list, page, AfterClick::Goes, window, cx).into_any_element()
    }
}

impl HousePage {
    /// One room, or all of them.
    fn page_of(
        &self,
        here: Option<&str>,
        all: &Rc<Vec<Device>>,
        rooms: &[Room<'_>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_alone = here.is_some();
        let here_now: Vec<Device> = match here {
            Some(_) => all.iter().filter(|device| device.room.as_deref() == here).cloned().collect(),
            None => all.to_vec(),
        };
        let has_any = |room: &Room<'_>| room.tiles.len() + room.readings.len() + room.more.len() > 0;
        let shown: Vec<_> = rooms
            .iter()
            .filter(|room| if is_alone { room.name == here } else { room.name.is_some() || has_any(room) })
            .collect();
        let title: SharedString = here.unwrap_or("All devices").to_owned().into();
        let detail = shown.first().filter(|_| is_alone).and_then(|room| room.warmth.as_ref());
        let detail = detail.map(|(value, unit)| words::measure(*value, Some(unit))).unwrap_or_default();
        let scenes = rooms.iter().find(|room| room.name.is_none() && !is_alone).and_then(|room| scenes(&room.scenes));
        // Rooms with little in them share a line, or most of the page would be empty.
        let is_small = |room: &Room<'_>| room.tiles.len() <= 2;
        let room = page_width(window, cx).as_f32() - list_room(LIST, WIDE, window, cx);
        let room_for_two = room > wide(740.).as_f32();
        let edge = if page_width(window, cx) < px(560.) { 16. } else { 28. };
        let width = (room - 2. * edge).min(WIDEST);
        let mut sections: Vec<AnyElement> = Vec::new();
        let mut left = shown.as_slice();
        while let [first, rest @ ..] = left {
            let turn = sections.len() + 1;
            match rest {
                [second, others @ ..] if room_for_two && is_small(first) && is_small(second) => {
                    let mut half = |room| {
                        let room = self.room(room, turn, is_alone, (width - BETWEEN) / 2., cx);
                        div().flex_1().min_w_0().child(room)
                    };
                    let (one, other) = (half(first), half(second));
                    sections.push(div().flex().gap(px(BETWEEN)).child(one).child(other).into_any_element());
                    left = others;
                }
                _ => {
                    sections.push(self.room(first, turn, is_alone, width, cx));
                    left = rest;
                }
            }
        }
        let known = known(notes(&here_now), all, cx);
        let content = div().id("house").size_full().scrolls().px(px(edge)).pt(px(18.)).pb(px(32.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(26.))
                .max_w(px(WIDEST))
                .mx_auto()
                .child(smooth("known").in_gap(px(26.)).children(known))
                .children(scenes.map(|scenes| {
                    let heading = div().text_subtitle(&cx.style()).child("Scenes");
                    div().flex().flex_col().gap(px(10.)).child(heading).child(scenes)
                }))
                .children(sections),
        );
        screen(Toolbar::new(title).detail(detail).inner(), content, cx).into_any_element()
    }
}

/// Devices by their name or room.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let all = House::of(cx).read(cx).devices().unwrap_or_default();
    let asked: Vec<&str> = words.split_whitespace().collect();
    let mut found: Vec<(bool, Device)> = Vec::new();
    for device in all.into_iter().filter(|device| !device.hidden) {
        let name = device.name.to_lowercase();
        let text = format!("{name} {}", device.room.as_deref().unwrap_or_default().to_lowercase());
        if !asked.is_empty() && asked.iter().all(|word| text.contains(word)) {
            found.push((!name.starts_with(words) || device.minor, device));
        }
    }
    found.sort_by_key(|(is_far, device)| (*is_far, device.kind, device.name.to_lowercase()));
    let hits = found.into_iter().take(6).map(|(_, device)| {
        let how = words::how(&device);
        let note: Vec<String> =
            device.room.clone().into_iter().chain(Some(how).filter(|how| !how.is_empty())).collect();
        Hit::new(words::icon(&device), device.name.clone(), note.join(" · "), move |window, cx| {
            controls::open(&device, window, cx);
        })
    });
    Task::ready(hits.collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::tests::device;

    #[test]
    fn everything_has_its_place() {
        let all = [
            device(json!({ "name": "Roof", "can": ["on"] })),
            device(json!({ "name": "Spots", "room": "kitchen", "can": ["on", "off"] })),
            device(json!({ "name": "Battery", "room": "kitchen", "kind": "sensor", "minor": true })),
            device(json!({ "name": "Air", "room": "Bath", "kind": "sensor", "what": "temperature", "value": 23 })),
            device(json!({ "name": "Old", "room": "Attic", "hidden": true })),
        ];
        let names = |with_hidden| rooms(&all, with_hidden).iter().map(|room| room.name).collect::<Vec<_>>();
        assert_eq!(names(false), [Some("kitchen"), Some("Bath"), None]);
        assert_eq!(names(true)[1], Some("Attic"));
        let rooms = rooms(&all, false);
        assert_eq!((rooms[1].readings.len(), rooms[1].warmth.clone()), (1, Some((23., "°C".into()))));
        assert_eq!((rooms[0].tiles.len(), rooms[0].more.len()), (1, 1));
    }
}
