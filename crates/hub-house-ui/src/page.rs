//! The page with the whole house: what is worth knowing, what sets many things at once, and then room by room.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Empty, Entity, FontWeight, MouseButton, MouseDownEvent, Pixels, Point,
    Role, SharedString, Task, Window, div, px,
};
use hub_app::{
    AccessChip, Account, AskHub, CONNECTIONS, Go, Hit, Loaded, ModelPicker, OnDesktop, Reference,
    could_not_load, did_not_work, go_to, go_to_and, gone, is_on_desktop, keep_in, kept, show_on_desktop,
    show_on_desktop_words, words::since,
};
use hub_client::{
    Session,
    protocol::{
        ai::AiUse,
        house::{self as house_model, APPLIANCE, ChangeNearby, Device, DeviceKind, Floor, Layout, NEARBY, Nearby},
        plugins::{PLUGINS, Plugins},
        search::Named,
    },
};
use hub_instructions_ui::{ABOUT_AUTOMATIONS, Instructions};
use hub_ui::{
    ActiveStyle, AfterClick, AppIcon, Button, Edge, Icon, Kind, ListKey, ListKeys, PAGE_EDGE, Picked, Reachable,
    Scrolls, Side, StyledText, Toolbar, Tools, Turn, apart, high, list_room, motion::Appears, open_menu, page_width,
    paper, progress_ring, region, screen, section, side, side_heading, side_icon, side_item, side_title, smooth, wide,
    with_list, with_title_sign,
};
use hub_views::{
    house::{self, Note, Opens, Room, Weight, note_of_nearby, notes, notes_of_plugins, rooms},
    models,
};
use uuid::Uuid;

use crate::{
    HOUSE, add, appliance,
    arrange::{self, OTHER_ROOMS, named},
    automations::{self, AUTOMATION, AllAutomations, AutomationPage},
    controls,
    details::Details,
    electricity::{ELECTRICITY, ENERGY, ElectricityPage, Prices},
    heating, import,
    network::{HasNetwork, MESH, NetworkPage, THREAD_NETWORK},
    other_apps::{self, OTHER_APPS},
    price_tile::has_price,
    scene::{self, scenes},
    signs,
    state::{House, act},
    tile::{MenuOn, Tiles, menu},
    update,
};

const AUTOMATIONS: &str = "Automations";
const LIST: &str = "house-rooms-list";
const WIDE: f32 = 210.;
/// The page does not get wider than this.
const WIDEST: f32 = 1180.;
/// Between two small rooms that share a line.
const BETWEEN: f32 = 28.;
/// From this many devices without a room on, it is work to sort them.
const MANY: usize = 4;

/// What a room looks like in the list. Many of them are the name of an icon.
pub fn sign_of(room: &str) -> Icon {
    let words = room.to_lowercase();
    // “Living room” first, and then “living” and “room”.
    let whole = words.replace(' ', "-");
    std::iter::once(whole.as_str()).chain(words.split_whitespace()).find_map(Icon::named).unwrap_or(Icon::Named("door"))
}

/// What of the home somebody looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Everywhere,
    Floor(Uuid),
    Room(Uuid),
}

pub struct HousePage {
    house: Entity<House>,
    /// Only administrators see them, and only they can do something about one that isn't connected.
    plugins: Loaded<Plugins>,
    /// The TVs and speakers that somebody could add. Only for those who may.
    nearby: Loaded<Vec<Nearby>>,
    /// In place of the others, everything about one of them.
    details: Option<Entity<Details>>,
    /// Instead of the devices, what the house does by itself.
    with_automations: bool,
    automation: Option<Entity<AutomationPage>>,
    /// What the assistant follows when it writes one, from the first time that somebody sees them.
    instructions: Option<Entity<Instructions>>,
    /// How the devices with Thread are connected.
    network: Option<Entity<NetworkPage>>,
    /// What electricity costs, and what uses it.
    electricity: Option<Entity<ElectricityPage>>,
    /// Which model writes them.
    writes: Entity<ModelPicker>,
    place: Place,
    with_hidden: bool,
    /// The rooms where somebody wanted to see the rest too.
    unfolded: HashSet<Option<Uuid>>,
    keys: ListKeys,
}

/// What the page shows, and in how much room.
#[derive(Clone, PartialEq)]
struct Seen {
    place: Place,
    details: Option<Entity<Details>>,
    with_automations: bool,
    automation: Option<Entity<AutomationPage>>,
    network: Option<Entity<NetworkPage>>,
    electricity: Option<Entity<ElectricityPage>>,
    title: SharedString,
    /// On which floor a room is, and how warm it is there.
    about: String,
    width: f32,
}

impl HousePage {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |window, cx| {
            let house = House::of(cx);
            cx.observe(&house, |this: &mut Self, house, cx| {
                let is_removed =
                    |details: &mut Entity<Details>| house.read(cx).is_removed_here(details.read(cx).device());
                this.details.take_if(is_removed);
                cx.notify();
            })
            .detach();
            let automations = AllAutomations::of(cx);
            cx.observe(&automations, |_, _, cx| cx.notify()).detach();
            let has_network = HasNetwork::of(cx);
            cx.observe(&has_network, |_, _, cx| cx.notify()).detach();
            let prices = Prices::of(cx);
            cx.observe(&prices, |_, _, cx| cx.notify()).detach();
            let waiting = import::Waiting::of(cx);
            cx.observe(&waiting, |_, _, cx| cx.notify()).detach();
            if cx.global::<Account>().me.role.is_in_charge() {
                let plugins = |session: Session| async move { session.plugins().await };
                Loaded::follow(cx, &[PLUGINS], |this: &mut Self| &mut this.plugins, plugins);
            }
            if add::may_add(cx) {
                let nearby = |session: Session| async move { session.nearby(false).await };
                Loaded::follow(cx, &[NEARBY], |this: &mut Self| &mut this.nearby, nearby);
            }
            let keys = ListKeys::new("Rooms", cx);
            keys.focus(window, cx);
            Self {
                house,
                plugins: Loaded::Loading,
                nearby: Loaded::Loading,
                details: None,
                with_automations: false,
                automation: None,
                instructions: None,
                network: None,
                electricity: None,
                writes: cx.new(|cx| ModelPicker::new(models::picker::Place::Mine(AiUse::Building), cx)),
                place: Place::Everywhere,
                with_hidden: false,
                unfolded: HashSet::new(),
                keys,
            }
        })
    }

    fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        (self.place, self.details) = (place, None);
        (self.with_automations, self.automation, self.network, self.electricity) = (false, None, None, None);
        self.keys.reveal();
        cx.notify();
    }

    /// What the house does by itself, or one of these.
    fn show_automations(&mut self, one: Option<Uuid>, cx: &mut Context<Self>) {
        (self.with_automations, self.details, self.network, self.electricity) = (true, None, None, None);
        let is_there = |page: &Entity<AutomationPage>, cx: &App| Some(page.read(cx).id()) == one;
        if self.automation.as_ref().is_none_or(|page| !is_there(page, cx)) {
            self.automation = one.map(|id| cx.new(|cx| AutomationPage::new(id, cx)));
        }
        cx.notify();
    }

    /// How the devices with Thread are connected, and where this one is among them.
    fn show_network(&mut self, device: Option<Uuid>, cx: &mut Context<Self>) {
        (self.with_automations, self.automation, self.details, self.electricity) = (false, None, None, None);
        if self.network.is_none() {
            let network = cx.new(NetworkPage::new);
            // The toolbar says something about it as well.
            cx.observe(&network, |_, _, cx| cx.notify()).detach();
            self.network = Some(network);
        }
        if let (Some(network), Some(device)) = (&self.network, device) {
            network.update(cx, |network, cx| network.show(device, cx));
        }
        cx.notify();
    }

    /// Nobody wants to add what is in the network now.
    fn dismiss_nearby(&mut self, cx: &mut Context<Self>) {
        let Loaded::Ready(nearby) = &mut self.nearby else { return };
        let new = nearby.iter_mut().filter(|found| !found.dismissed);
        let ids: Vec<String> = new.map(|found| {
            found.dismissed = true;
            found.id.clone()
        }).collect();
        let change = |ids: Vec<String>, dismissed: bool| async move |session: Session| {
            for id in ids {
                session.change_nearby(&ChangeNearby { id, dismissed }).await?;
            }
            Ok(())
        };
        let session = Account::session(cx);
        let (dismissed, back) = (change(ids.clone(), true)(session), change(ids, false));
        cx.ask(dismissed, move |_, answer: Result<(), _>, cx| match answer {
            Ok(()) => gone("You can still add it under “Add device”", back, cx),
            Err(error) => did_not_work("Couldn't dismiss it.", &error, cx),
        })
        .detach();
        cx.notify();
    }

    fn show_electricity(&mut self, cx: &mut Context<Self>) {
        (self.with_automations, self.automation, self.details, self.network) = (false, None, None, None);
        if self.electricity.is_none() {
            self.electricity = Some(cx.new(ElectricityPage::new));
        }
        cx.notify();
    }

    fn look_at(&mut self, device: &Device, cx: &mut Context<Self>) {
        if self.details.as_ref().is_none_or(|details| details.read(cx).device() != device.id) {
            self.details = Some(cx.new(|cx| Details::new(device, cx)));
        }
        cx.notify();
    }

    fn list(
        &self,
        place: Place,
        rooms: &[Room<'_>],
        layout: &Layout,
        hidden: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Side {
        const ALL: &str = "All devices";
        let is_here =
            |one: Place| place == one && !self.with_automations && self.network.is_none() && self.electricity.is_none();
        let all = self
            .keys
            .item("everything", Icon::Named("smart-home"), ALL, is_here(Place::Everywhere), cx)
            .on_click(cx.listener(|this, _, _, cx| this.go(Place::Everywhere, cx)));
        // An older hub has none.
        let automations = AllAutomations::of(cx).read(cx).count().map(|count| {
            let count = (count > 0).then(|| SharedString::from(count.to_string()));
            side_item("automations", Icon::Named(AUTOMATION), AUTOMATIONS, count, self.with_automations, cx)
                .on_click(cx.listener(|this, _, _, cx| this.show_automations(None, cx)))
        });
        let network = HasNetwork::of(cx).read(cx).is_there().then(|| {
            side_item("thread-network", Icon::Named(MESH), THREAD_NETWORK, None, self.network.is_some(), cx)
                .on_click(cx.listener(|this, _, _, cx| this.show_network(None, cx)))
        });
        let prices = Prices::of(cx);
        let electricity = prices.read(cx).is_there(cx).then(|| {
            let price = prices.read(cx).now().map(|now| SharedString::from(now.price));
            side_item("electricity", Icon::Named(ENERGY), ELECTRICITY, price, self.electricity.is_some(), cx)
                .on_click(cx.listener(|this, _, _, cx| this.show_electricity(cx)))
        });
        let other_apps = other_apps::may_see(cx).then(|| {
            side_item("other-apps", Icon::Named("apps"), OTHER_APPS, None, false, cx)
                .on_click(|_, window, cx| other_apps::open(window, cx))
        });
        let mut rows: Vec<(Place, SharedString)> = vec![(Place::Everywhere, ALL.into())];
        let mut items: Vec<AnyElement> = Vec::new();
        for floor in layout.floors.iter().rev().map(Some).chain([None]) {
            let mut on = rooms.iter().filter(|room| room.floor == floor && room.id.is_some()).peekable();
            match floor {
                Some(floor) => {
                    let place = Place::Floor(floor.id);
                    rows.push((place, floor.name.clone().into()));
                    items.push(self.floor_item(floor, is_here(place), cx));
                }
                None if on.peek().is_some() => {
                    let words = if layout.floors.is_empty() { "Rooms" } else { OTHER_ROOMS };
                    items.push(side_heading(words, cx).into_any_element());
                }
                None => {}
            }
            for room in on {
                let Some((id, name)) = room.id.zip(room.name) else { continue };
                let warmth = room.warmth.as_ref();
                let warmth = warmth.map(|(value, unit)| house::measure(*value, Some(unit), region()).into());
                let (place, front) = (Place::Room(id), side_icon(sign_of(name), cx));
                rows.push((place, name.to_owned().into()));
                let item = self
                    .keys
                    .item_with(named("room", id), front, name.to_owned(), warmth, is_here(place), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(place, cx)))
                    .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        arrange::room_menu(id, event.position, window, cx);
                    });
                items.push(item.into_any_element());
            }
        }
        let on_key = cx.listener(|this, key: &ListKey<Place>, window, cx| match key {
            ListKey::Select(place) => this.go(*place, cx),
            // On to the devices.
            ListKey::Open(_) => window.focus_next(cx),
            _ => {}
        });
        // Right below the rooms, because that is where people look for it.
        if arrange::may_arrange(cx) {
            if layout.rooms.is_empty() {
                // All of them at once, with names to choose from.
                items.extend(layout.floors.is_empty().then(|| side_heading("Rooms", cx).into_any_element()));
                let add = side_item("add-rooms", Icon::Add, "Add rooms", None, false, cx);
                items.push(add.on_click(|_, window, cx| arrange::open(window, cx)).into_any_element());
            } else {
                let floor = match place {
                    Place::Everywhere => None,
                    Place::Floor(id) => Some(id),
                    Place::Room(id) => layout.room(id).and_then(|room| room.floor),
                };
                let new = side_item("new-room", Icon::Add, "New room", None, false, cx);
                let new = new.on_click(move |_, window, cx| arrange::new_room(floor, true, window, cx));
                let edit = side_item("edit-rooms", Icon::Edit, "Edit rooms and floors", None, false, cx);
                let edit = edit.on_click(|_, window, cx| arrange::open(window, cx));
                // Nobody should take these for rooms on the last floor.
                let apart = (!layout.floors.is_empty()).then(|| div().flex_none().h(px(8.)).into_any_element());
                items.extend(apart.into_iter().chain([new.into_any_element(), edit.into_any_element()]));
            }
        }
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
        let here = match place {
            Place::Room(id) => Some(id),
            _ => None,
        };
        let new = div().id("something-new").capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
            ask_what_to_add(here, event.position, window, cx);
        });
        let tools = Tools::new().tool(new.child(Button::icon_only("new", Icon::Add, "Add")));
        let content = div().size_full().flex().flex_col().child(side_title(HOUSE.name, tools, window, cx)).child(
            self.keys
                .over(div(), rows, Some(&place), move |key, window, cx| on_key(&key, window, cx), cx)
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
                .children(automations)
                .children(electricity)
                .children(network)
                .children(other_apps)
                .children(items)
                .child(div().flex_1().min_h(px(12.)))
                .children(show),
        );
        side(LIST, Edge::Left, WIDE, content, cx)
    }

    /// A floor stands over its rooms, and shows all of them.
    fn floor_item(&self, floor: &Floor, is_here: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (id, name) = (floor.id, SharedString::from(floor.name.clone()));
        let row = div()
            .id(named("floor", id))
            .aria_label(name.clone())
            .relative()
            .flex()
            .items_center()
            .h(high(28.))
            .px(px(10.))
            .text_caption(&style)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if is_here { style.colors.text } else { style.colors.text_tertiary })
            .child(div().min_w_0().truncate().child(name));
        let row = self
            .keys
            .row(row, is_here, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.go(Place::Floor(id), cx)))
            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                arrange::floor_menu(id, event.position, window, cx);
            });
        div().flex_none().pt(px(10.)).child(row).into_any_element()
    }

    fn room(&self, room: &Room<'_>, is_alone: bool, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = room.id;
        let key: SharedString = id.map_or_else(|| "elsewhere".into(), |id| format!("room {id}").into());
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
        // There are no rooms yet.
        let is_start = is_alone && id.is_none() && arrange::may_arrange(cx);
        let start = is_start.then(|| {
            let add = Button::new("start", "Add rooms").icon(Icon::Add).kind(Kind::Subtle);
            add.on_click(|_, window, cx| arrange::open(window, cx))
        });
        // Names often tell where something is, and nobody likes to sort eighty devices.
        let sorts = (id.is_none() && (is_start || !is_alone) && room.tiles.len() >= MANY).then(|| {
            let ask = |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let words =
                    "Some of our smart home devices aren't assigned to a room. Assign them based on their names.";
                hub_chat_ui::ask(words.into(), cx);
            };
            Button::new("sort", "Assign rooms with AI").icon(Icon::Assistant).kind(Kind::Subtle).on_click(ask)
        });
        // In the room itself, the page has its name.
        let name = (is_start || !is_alone).then(|| {
            let others = if is_start { "Devices" } else { "Other devices" };
            let words = room.name.unwrap_or(others).to_owned();
            let name = div().text_subtitle(&style).truncate().child(words);
            match id {
                Some(id) => div()
                    .id(SharedString::from(format!("{key} name")))
                    .role(gpui_kit::Role::Link)
                    .min_w_0()
                    .hover(|this| this.opacity(0.75))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Place::Room(id), cx)))
                    .child(name)
                    .into_any_element(),
                None => name.into_any_element(),
            }
        });
        let warms = id.filter(|id| is_alone && heating::may_set(cx) && heating::is_worth_it(*id, cx)).map(|id| {
            let set =
                Button::new("heating", "Set up heating and cooling").icon(Icon::Named("thermostat")).kind(Kind::Subtle);
            set.on_click(move |_, window, cx| heating::open(id, None, window, cx))
        });
        let has_heading = name.is_some() || off.is_some() || warms.is_some();
        // A room that keeps its temperature says what it is doing about it.
        let heats = id.filter(|_| !is_alone).and_then(|id| heating::says(id, cx));
        let warm = room.warmth.as_ref().filter(|_| !is_alone);
        let warm = heats.or_else(|| warm.map(|(value, unit)| house::measure(*value, Some(unit), region())));
        let heading = has_heading.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .min_h(style.metrics.control_height)
                .child(div().flex_1().min_w_0().flex().items_baseline().gap(px(10.)).children(name).children(warm.map(
                    |warm| {
                        div().flex_1().min_w_0().truncate().text_body(&style).text_color(c.text_secondary).child(warm)
                    },
                )))
                .children(start)
                .children(sorts)
                .children(warms)
                .children(off)
        });
        let of = |devices: &[&Device]| -> Vec<Device> { devices.iter().map(|device| (*device).clone()).collect() };
        let is_open = self.unfolded.contains(&id) || (room.tiles.is_empty() && room.readings.is_empty());
        let (usable, others): (Vec<&Device>, Vec<&Device>) =
            room.more.iter().partition(|device| !device.can.is_empty());
        let more = (!room.more.is_empty()).then(|| {
            let words = if is_open { "Show less".to_owned() } else { format!("{} more", room.more.len()) };
            Button::new(SharedString::from(format!("{key} more")), words).unfolds(is_open).kind(Kind::Subtle).on_click(
                cx.listener(move |this, _, _, cx| {
                    if !this.unfolded.remove(&id) {
                        this.unfolded.insert(id);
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
            .children(id.and_then(|_| scenes(&room.scenes, width)))
            .when(!room.tiles.is_empty(), |this| this.child(Tiles::new(key.clone(), of(&room.tiles)).as_wide_as(width)))
            .child(smooth(SharedString::from(format!("{key} unfolds"))).in_gap(px(10.)).children(rest))
            .children(more.map(|more| div().flex().child(more)))
            .appears(SharedString::from(format!("{key} rises")))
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
        let (first, second) = match house::says_nothing(device) {
            true => (device.name.clone(), None),
            false => (house::how(device, region()), Some(house::name_beside(device, devices).into_owned())),
        };
        div()
            .id(SharedString::from(format!("{key} reading {index}")))
            .role(gpui_kit::Role::Button)
            .aria_label(format!("{}. {}", device.name, house::how(device, region())))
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
            .reachable(cx)
            .on_click(move |_: &ClickEvent, window, cx| controls::open(&of, window, cx))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu(&menued, MenuOn::Tile, event.position, window, cx);
            })
            .child(paper(px(17.)))
            .child(signs::icon(device).size(px(16.)).flex_none())
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_strong(&style)
                            .when(is_lively, |this| this.text_color(c.accent_text))
                            .child(first),
                    )
                    .children(second.map(|name| div().min_w_0().truncate().text_caption(&style).child(name))),
            )
    });
    (!devices.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).children(chips))
}

/// What is worth knowing, with what can be done about it right there.
fn known(
    notes: Vec<Note>,
    all: &Rc<Vec<Device>>,
    dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Option<Div> {
    let style = cx.style();
    let c = style.colors.clone();
    if notes.is_empty() {
        return None;
    }
    let mut dismiss = Some(dismiss);
    let chips = notes.into_iter().enumerate().map(|(index, note)| {
        let devices: Vec<Device> = all.iter().filter(|device| note.devices.contains(&device.id)).cloned().collect();
        let listed = if note.opens == Opens::Devices { devices.clone() } else { Vec::new() };
        let act_on = note.act.map(|(label, command)| {
            Button::new(("do", index), label).kind(Kind::Subtle).on_click(move |_, window, cx| {
                cx.stop_propagation();
                for device in &devices {
                    act(device, command.clone(), window, cx);
                }
            })
        });
        let opens = note.opens;
        let act_on = act_on.or((opens != Opens::Devices).then(|| {
            let label = if opens == Opens::Adding { "Add" } else { "Show" };
            Button::new(("do", index), label).kind(Kind::Subtle).on_click(move |_, window, cx| {
                cx.stop_propagation();
                match opens {
                    Opens::Connections => go_to(CONNECTIONS, cx),
                    Opens::Adding => add::open(None, window, cx),
                    _ => update::open(window, cx),
                }
            })
        }));
        let cross = (opens == Opens::Adding).then(|| dismiss.take()).flatten().map(|dismiss| {
            Button::icon_only("dismiss-nearby", Icon::Close, "Dismiss").small().on_click(dismiss)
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
                Weight::Danger => this.bg(c.critical_background),
                Weight::Mind => this.bg(c.waiting_background),
                Weight::Fine => this.child(paper(px(12.))),
            })
            .when(!listed.is_empty(), |this| {
                this.hover(|this| this.opacity(0.75)).on_click(move |event, window, cx| match listed.as_slice() {
                    [one] => controls::open(one, window, cx),
                    several => list(several, event.position(), window, cx),
                })
            })
            .child(signs::named(note.icon).size(px(20.)).flex_none())
            .child(div().min_w_0().truncate().text_strong(&style).child(note.words))
            .child(div().flex().flex_none().items_center().gap(px(2.)).children(act_on).children(cross))
    });
    Some(div().flex().flex_wrap().gap(px(10.)).children(chips))
}

/// Which devices it is about, with where and how each of them is. One of them leads to its controls.
fn list(devices: &[Device], place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let option = |device: &Device| {
        let how = match (device.silent_since, device.details.battery) {
            (Some(moment), _) if !device.reachable && !device.is_connecting() => {
                format!("Offline since {}", since(moment))
            }
            (_, Some(left)) if house::is_low(left) => format!("Battery: {}%", left.round()),
            _ => house::how(device, region()),
        };
        let about: Vec<String> = device.room.iter().cloned().chain([how]).filter(|words| !words.is_empty()).collect();
        Picked::from(device.name.clone()).icon(signs::icon(device)).note(about.join(" · "))
    };
    let options = devices.iter().map(option).collect();
    let devices = devices.to_vec();
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(device) = devices.get(index) {
            controls::open(device, window, cx);
        }
    };
    open_menu(place, options, pick, window, cx);
}

/// There is nothing to show before somebody has added a device, or has connected something that has some.
fn nothing(cx: &App) -> AnyElement {
    let style = cx.style();
    let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
    let may_add = add::may_add(cx);
    let words = match (may_add, is_in_charge) {
        (_, true) => {
            "Add devices that have a Matter QR code, move here from Home Assistant, or connect a system that you already use."
        }
        (true, false) => {
            "Add devices that have a Matter QR code. An administrator can connect systems such as Home Assistant."
        }
        (false, false) => "Your parents can add lights, heating, locks and sensors.",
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
        .child(
            div()
                .pt(px(12.))
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(8.))
                .when(may_add, |this| {
                    let add = Button::new("add", "Add device").primary().large();
                    this.child(add.on_click(|_, window, cx| add::open(None, window, cx)))
                })
                .when(import::may_import(cx), |this| {
                    let import = Button::new("import", "Import from Home Assistant").large();
                    this.child(import.on_click(|_, window, cx| import::open(window, cx)))
                })
                .when(is_in_charge, |this| {
                    let connect = Button::new("connect", "Connect a system").large();
                    this.child(connect.on_click(|_, _, cx| go_to(CONNECTIONS, cx)))
                }),
        )
        .appears("nothing")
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
        let hidden = all.iter().filter(|device| device.hidden && device.part_of.is_none()).count();
        let layout = house.layout();
        let sorted = heating::in_rooms(all.to_vec(), cx);
        let rooms = rooms(&sorted, &layout, self.with_hidden);
        // A room can go away while somebody looks at it, and then this is the whole house again.
        let is_there = match self.place {
            Place::Everywhere => true,
            Place::Floor(id) => layout.floor(id).is_some(),
            Place::Room(id) => rooms.iter().any(|room| room.id == Some(id)),
        };
        let place = if is_there { self.place } else { Place::Everywhere };
        // The same goes for a device that somebody has removed.
        let details = self.details.clone().filter(|details| {
            let id = details.read(cx).device();
            all.iter().any(|device| device.id == id)
        });
        let automation = self.automation.clone().filter(|page| {
            let all = AllAutomations::of(cx);
            let is_loading = all.read(cx).count().is_none();
            is_loading || all.read(cx).get(page.read(cx).id()).is_some()
        });
        let here = (place, details, self.with_automations, automation, self.network.clone(), self.electricity.clone());
        let turn = Turn::to("here", here, window, cx);
        let width = page_width(window, cx).as_f32() - list_room(LIST, WIDE, window, cx);
        let page = turn.draw(|(place, details, with_automations, automation, network, electricity)| {
            let (title, about) = match *place {
                Place::Everywhere => (None, String::new()),
                Place::Floor(id) => (layout.floor(id).map(|floor| floor.name.clone()), String::new()),
                Place::Room(id) => {
                    let room = rooms.iter().find(|room| room.id == Some(id));
                    let floor = room.and_then(|room| room.floor).map(|floor| floor.name.clone());
                    let warmth = heating::says(id, cx).or_else(|| {
                        let (value, unit) = room.and_then(|room| room.warmth.as_ref())?;
                        Some(house::measure(*value, Some(unit), region()))
                    });
                    let about: Vec<String> = floor.into_iter().chain(warmth).collect();
                    (room.and_then(|room| room.name).map(str::to_owned), about.join(" · "))
                }
            };
            let seen = Seen {
                place: *place,
                details: details.clone(),
                with_automations: *with_automations,
                automation: automation.clone(),
                network: network.clone(),
                electricity: electricity.clone(),
                title: title.map_or_else(|| "All devices".into(), Into::into),
                about,
                width,
            };
            apart("page", seen, window, cx, Self::page).into_any_element()
        });
        let list = self.list(place, &rooms, &layout, hidden, window, cx);
        with_list(list, page, AfterClick::Goes, window, cx).into_any_element()
    }
}

impl HousePage {
    /// What is seen of the house. Scrolling only draws the toolbar and moves the rest, which is drawn apart.
    fn page(&mut self, seen: &Seen, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(details) = &seen.details {
            return self.details(details, cx);
        }
        if seen.with_automations {
            return self.automations(seen.automation.as_ref(), window, cx);
        }
        if let Some(network) = &seen.network {
            let toolbar = Toolbar::new(THREAD_NETWORK).detail(network.read(cx).about()).inner();
            return screen(toolbar, network.clone(), cx).into_any_element();
        }
        if let Some(electricity) = &seen.electricity {
            electricity.update(cx, |page, _| page.fits(seen.width));
            let widget = OnDesktop::Electricity;
            let to_desktop = (has_price(cx) && !is_on_desktop(&widget, cx)).then(|| {
                let words = show_on_desktop_words(cx);
                let button = Button::icon_only("price-on-desktop", Icon::Named("computer"), words).kind(Kind::Subtle);
                button.on_click(cx.listener(move |_, _, _, cx| {
                    show_on_desktop(&widget, true, cx);
                    cx.notify();
                }))
            });
            let about = electricity.read(cx).about(cx);
            let toolbar = Toolbar::new(ELECTRICITY).detail(about).inner();
            let toolbar = match to_desktop {
                Some(button) => toolbar.right(button),
                None => toolbar,
            };
            return screen(toolbar, electricity.clone(), cx).into_any_element();
        }
        let devices = apart("devices", seen.clone(), window, cx, Self::devices);
        let content = div().id("house").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(32.)).child(devices);
        let toolbar = Toolbar::new(seen.title.clone()).detail(seen.about.clone()).inner();
        // What a room and a floor have to offer. Only adults can change a floor.
        type Menu = fn(Uuid, Point<Pixels>, &mut Window, &mut App);
        let menu: Option<(Uuid, Menu)> = match seen.place {
            Place::Room(id) => Some((id, arrange::room_menu)),
            Place::Floor(id) if arrange::may_arrange(cx) => Some((id, arrange::floor_menu)),
            _ => None,
        };
        let toolbar = match menu {
            Some((id, menu)) => toolbar.right(options(move |place, window, cx| menu(id, place, window, cx))),
            None => toolbar,
        };
        screen(toolbar, content, cx).into_any_element()
    }

    fn instructions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Instructions> {
        if let Some(known) = &self.instructions {
            return known.clone();
        }
        let new = cx.new(|cx| Instructions::for_automations(window, cx));
        cx.observe(&new, |_, _, cx| cx.notify()).detach();
        self.instructions.insert(new).clone()
    }

    /// What the house does by itself, or everything about one of these.
    fn automations(
        &mut self,
        one: Option<&Entity<AutomationPage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(page) = one else {
            let new = Button::new("new-automation", "New automation").icon(Icon::Add);
            let toolbar = Toolbar::new(AUTOMATIONS)
                .inner()
                .right(self.writes.clone())
                .right(new.on_click(|_, _, cx| automations::ask_for_new(cx)));
            let this = cx.entity();
            let open = move |id: Uuid, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.show_automations(Some(id), cx));
            };
            let list = automations::list(open, cx);
            let instructions = self.instructions(window, cx);
            // Before there is an automation, nobody has to think about how they are written.
            let has_some = AllAutomations::of(cx).read(cx).count().is_some_and(|count| count > 0);
            let instructions = (has_some || instructions.read(cx).has_any()).then(|| {
                let all = section("Instructions", ABOUT_AUTOMATIONS, cx).child(instructions);
                automations::column().pt(px(12.)).child(all)
            });
            let content = div()
                .id("automations")
                .size_full()
                .scrolls()
                .px(PAGE_EDGE)
                .pt(px(18.))
                .pb(px(32.))
                .child(list)
                .children(instructions);
            let list = screen(toolbar, content, cx);
            // Then each of them says it.
            return match AllAutomations::of(cx).read(cx).differ() {
                true => with_title_sign("automations-differ", |_, _| Empty.into_any_element(), list).into_any_element(),
                false => list.into_any_element(),
            };
        };
        let id = page.read(cx).id();
        let known = AllAutomations::of(cx).read(cx).get(id).map(|one| (one.name.clone(), one.audience));
        let (name, audience) = known.unzip();
        let back = Button::back("back").on_click(cx.listener(|this, _, _, cx| this.show_automations(None, cx)));
        let of = page.clone();
        let delete = Button::icon_only("delete", Icon::Delete, "Delete automation")
            .on_click(move |_, window, cx| of.update(cx, |page, cx| page.delete(window, cx)));
        let toolbar = Toolbar::new(name.unwrap_or_default()).lead(back).inner().right(delete);
        let whole = screen(toolbar, page.clone(), cx);
        let sign = move |_: &mut Window, _: &mut App| match audience {
            Some(audience) => AccessChip::new("automation-access", Named::thing(id), audience).into_any_element(),
            None => Empty.into_any_element(),
        };
        with_title_sign(format!("automation {id} {audience:?}"), sign, whole).into_any_element()
    }

    /// Everything about one device.
    fn details(&self, details: &Entity<Details>, cx: &mut Context<Self>) -> AnyElement {
        let device = self.house.read(cx).device(details.read(cx).device());
        let back = Button::back("back").on_click(cx.listener(|this, _, _, cx| {
            this.details = None;
            cx.notify();
        }));
        let name = device.as_ref().map(|device| device.name.clone()).unwrap_or_default();
        let how = device.as_ref().map(|device| house::how(device, region())).unwrap_or_default();
        let toolbar = Toolbar::new(name).detail(how).lead(back).inner();
        let controls = device.filter(|device| !device.can.is_empty()).map(|device| {
            Button::icon_only("controls", Icon::Named("adjust"), "All controls")
                .on_click(move |_, window, cx| controls::open(&device, window, cx))
        });
        let toolbar = match controls {
            Some(controls) => toolbar.right(controls),
            None => toolbar,
        };
        let toolbar = match self.house.read(cx).device(details.read(cx).device()) {
            Some(device) => toolbar.right(more(&device)),
            None => toolbar,
        };
        screen(toolbar, details.clone(), cx).into_any_element()
    }

    /// The devices of one room, or of all of them.
    fn devices(&mut self, seen: &Seen, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let house = self.house.read(cx);
        let (all, layout) = (Rc::new(house.devices().unwrap_or_default()), house.layout());
        let sorted = heating::in_rooms(all.to_vec(), cx);
        let rooms = rooms(&sorted, &layout, self.with_hidden);
        let is_seen = |room: &Room<'_>| match seen.place {
            Place::Everywhere => true,
            Place::Floor(id) => room.floor.is_some_and(|floor| floor.id == id),
            Place::Room(id) => room.id == Some(id),
        };
        // A home without rooms has no names over its devices.
        let is_alone = matches!(seen.place, Place::Room(_)) || rooms.iter().all(|room| room.id.is_none());
        let shown: Vec<&Room<'_>> = rooms.iter().filter(|room| is_seen(room) && !room.is_empty()).collect();
        if shown.is_empty() && seen.place != Place::Everywhere {
            return no_devices(seen.place, &layout, cx);
        }
        let here_now: Vec<Device> = match seen.place {
            Place::Everywhere => all.to_vec(),
            _ => all.iter().filter(|device| shown.iter().any(|room| room.id == device.room_id)).cloned().collect(),
        };
        let (is_everywhere, has_floors) = (seen.place == Place::Everywhere, !layout.floors.is_empty());
        // These are at the top, so there may be nothing else that is in no room.
        let elsewhere = shown.iter().find(|room| room.id.is_none());
        let scenes = elsewhere.and_then(|room| scenes(&room.scenes, seen.width));
        let has_more = |room: &Room<'_>| room.tiles.len() + room.readings.len() + room.more.len() > 0;
        let shown: Vec<_> = shown.into_iter().filter(|room| room.id.is_some() || has_more(room)).collect();
        // Rooms with little in them share a line, or most of the page would be empty.
        let is_small = |room: &Room<'_>| room.tiles.len() <= 2;
        let room_for_two = seen.width > wide(740.).as_f32();
        let width = (seen.width - 2. * PAGE_EDGE.as_f32()).min(WIDEST);
        let mut sections: Vec<AnyElement> = Vec::new();
        for on_floor in shown.chunk_by(|one, other| (one.floor, one.id.is_none()) == (other.floor, other.id.is_none()))
        {
            let mut lines: Vec<AnyElement> = Vec::new();
            let mut left = on_floor;
            while let [first, rest @ ..] = left {
                match rest {
                    [second, others @ ..] if room_for_two && is_small(first) && is_small(second) => {
                        let mut half = |room| {
                            let room = self.room(room, is_alone, (width - BETWEEN) / 2., cx);
                            div().flex_1().min_w_0().child(room)
                        };
                        let (one, other) = (half(first), half(second));
                        lines.push(div().flex().gap(px(BETWEEN)).child(one).child(other).into_any_element());
                        left = others;
                    }
                    _ => {
                        lines.push(self.room(first, is_alone, width, cx));
                        left = rest;
                    }
                }
            }
            let floor = on_floor.first().filter(|room| is_everywhere && has_floors && room.id.is_some());
            let floor = floor.map(|room| self.floor_heading(room.floor, cx));
            let whole = div().flex().flex_col().gap(px(26.)).children(lines);
            sections.push(div().flex().flex_col().gap(px(12.)).children(floor).child(whole).into_any_element());
        }
        let mut notes = notes(&here_now, region());
        if let (Place::Everywhere, Some(plugins)) = (seen.place, self.plugins.ready()) {
            let after = notes.iter().take_while(|note| note.weight != Weight::Fine).count();
            notes.splice(after..after, notes_of_plugins(&plugins.added));
        }
        if let (Place::Everywhere, Some(nearby)) = (seen.place, self.nearby.ready()) {
            let after = notes.iter().take_while(|note| note.weight != Weight::Fine).count();
            notes.splice(after..after, note_of_nearby(nearby));
        }
        let dismiss = cx.listener(|this, _: &ClickEvent, _, cx| this.dismiss_nearby(cx));
        let known = known(notes, &all, dismiss, cx);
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
            .children(sections)
            .into_any_element()
    }

    /// Over the rooms of a floor on the page with everything, and over those that are on none.
    fn floor_heading(&self, floor: Option<&Floor>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let heading = div().text_body(&style).text_color(style.colors.text_secondary);
        let Some(Floor { id, name }) = floor.cloned() else {
            return heading.child(OTHER_ROOMS).into_any_element();
        };
        heading
            .id(named("floor heading", id))
            .role(Role::Link)
            .aria_label(name.clone())
            .hover(|this| this.opacity(0.75))
            .on_click(cx.listener(move |this, _, _, cx| this.go(Place::Floor(id), cx)))
            .child(name)
            .into_any_element()
    }
}

/// A room that nothing is in yet, or a floor.
fn no_devices(place: Place, layout: &Layout, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let room = match place {
        Place::Room(id) => layout.room(id).cloned(),
        _ => None,
    };
    let sign = room.as_ref().map_or(Icon::Named("door"), |room| sign_of(&room.name));
    let words = if room.is_some() { "No devices in this room" } else { "No devices on this floor" };
    let add = room.map(|room| {
        let add = Button::new("add-devices", "Add devices").icon(Icon::Add).primary();
        div().pt(px(8.)).child(add.on_click(move |_, window, cx| arrange::choose_devices(&room, window, cx)))
    });
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .pt(px(72.))
        .child(sign.size(px(40.)).text_color(style.colors.text_tertiary))
        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
        .children(add)
        .appears("no devices")
        .into_any_element()
}

/// The button with what else there is to do, as a menu where somebody clicked.
fn options(open: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Button {
    let button = Button::icon_only("options", Icon::More, "More options");
    button.on_click(move |event, window, cx| open(event.position(), window, cx))
}

/// `room` is the one that somebody looks at.
fn ask_what_to_add(room: Option<Uuid>, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    type Does = fn(Option<Uuid>, &mut Window, &mut App);
    let mut options: Vec<(Picked, Does)> = Vec::new();
    if add::may_add(cx) {
        options.push((Picked::from("Add device").icon(Icon::Named("plug")), |room, window, cx| {
            add::open(room, window, cx)
        }));
    }
    if arrange::may_arrange(cx) {
        options.push((Picked::from("New lamp or appliance").icon(Icon::Named("idea")), |room, window, cx| {
            appliance::open_new(None, room, window, cx);
        }));
        options.push((Picked::from("New room").icon(Icon::Named("door")), |_, window, cx| {
            arrange::new_room(None, true, window, cx);
        }));
    }
    if scene::may_make(cx) {
        options.push((Picked::from("New scene").icon(Icon::Named("palette")), |room, window, cx| {
            scene::open_new(room, window, cx);
        }));
    }
    let automation = Picked::from("New automation").icon(Icon::Named("automation"));
    options.push((automation, |_, _, cx| automations::ask_for_new(cx)));
    if import::may_import(cx) {
        let import = Picked::from("Import from Home Assistant").icon(Icon::Download);
        options.push((import, |_, window, cx| import::open(window, cx)));
    }
    let (options, does): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(does) = does.get(index) {
            does(room, window, cx);
        }
    };
    open_menu(place, options, pick, window, cx);
}

/// What else there is to do with it.
fn more(device: &Device) -> impl IntoElement + use<> {
    let device = device.clone();
    let button = Button::icon_only("more", Icon::More, "More options");
    div()
        .id("more-of-it")
        .capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
            menu(&device, MenuOn::Page, event.position, window, cx);
        })
        .child(button)
}

/// Shows everything about a device of the hub's own smart home, from anywhere in the app.
pub fn show_details(device: &Device, cx: &mut App) {
    let device = device.clone();
    let look = move |window: &mut Window, cx: &mut App| {
        HousePage::of(window, cx).update(cx, |page, cx| page.look_at(&device, cx));
    };
    go_to_and(HOUSE.id, look, cx);
}

/// The page of an automation, from anywhere in the app.
pub fn show_automation(id: Uuid, cx: &mut App) {
    let look = move |window: &mut Window, cx: &mut App| {
        HousePage::of(window, cx).update(cx, |page, cx| page.show_automations(Some(id), cx));
    };
    go_to_and(HOUSE.id, look, cx);
}

/// The page of a room, from anywhere in the app.
pub fn show_room(id: Uuid, cx: &mut App) {
    show_place(Place::Room(id), cx);
}

/// What electricity costs and what uses it, from anywhere in the app.
pub fn show_electricity(cx: &mut App) {
    let look = |window: &mut Window, cx: &mut App| {
        HousePage::of(window, cx).update(cx, |page, cx| page.show_electricity(cx));
    };
    go_to_and(HOUSE.id, look, cx);
}

/// How to open an automation that somebody hears of elsewhere, such as in the chat in which the assistant has made it.
pub fn opens(thing: &Reference, _: &App) -> Option<Go> {
    let id = thing.is("home", "automation")?;
    Some(Rc::new(move |_, cx| show_automation(id, cx)))
}

/// The page of a room or a floor, from anywhere in the app.
fn show_place(place: Place, cx: &mut App) {
    let look = move |window: &mut Window, cx: &mut App| {
        HousePage::of(window, cx).update(cx, |page, cx| page.go(place, cx));
    };
    go_to_and(HOUSE.id, look, cx);
}

/// The Thread network, and where a device is in it, from anywhere in the app.
pub fn show_network(device: Option<Uuid>, cx: &mut App) {
    let look = move |window: &mut Window, cx: &mut App| {
        HousePage::of(window, cx).update(cx, |page, cx| page.show_network(device, cx));
    };
    go_to_and(HOUSE.id, look, cx);
}

/// The page with all automations, from anywhere in the app.
pub fn show_automations(cx: &mut App) {
    let look = move |window: &mut Window, cx: &mut App| {
        HousePage::of(window, cx).update(cx, |page, cx| page.show_automations(None, cx));
    };
    go_to_and(HOUSE.id, look, cx);
}

/// Devices by their name or room, and rooms, floors and automations by their name.
pub fn find_everywhere(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let house = House::of(cx).read(cx);
    let (all, layout) = (house.devices().unwrap_or_default(), house.layout());
    let asked: Vec<&str> = words.split_whitespace().collect();
    let has_all = |text: &str| !asked.is_empty() && asked.iter().all(|word| text.contains(word));
    let floors = layout.floors.iter().filter(|floor| has_all(&floor.name.to_lowercase())).map(floor_hit);
    let rooms = layout.rooms.iter().filter(|room| has_all(&layout.full_name(room).to_lowercase()));
    let places: Vec<Hit> = floors.chain(rooms.map(|room| room_hit(room, &layout))).take(4).collect();
    let mut found: Vec<(bool, Device)> = Vec::new();
    for device in all.into_iter().filter(|device| !device.hidden) {
        let name = device.name.to_lowercase();
        let room = house.room_of(&device).unwrap_or_default().to_lowercase();
        if has_all(&format!("{name} {room}")) {
            found.push((!name.starts_with(words) || device.minor || device.part_of.is_some(), device));
        }
    }
    found.sort_by_key(|(is_far, device)| (*is_far, device.kind, device.name.to_lowercase()));
    let devices: Vec<Hit> = found.into_iter().take(6).map(|(_, device)| hit(&device, house)).collect();
    let has_network = HasNetwork::of(cx).read(cx).is_there() && has_all("thread network mesh health");
    let network =
        has_network.then(|| Hit::new(Icon::Named(MESH), THREAD_NETWORK, "Smart home", |_, cx| show_network(None, cx)));
    let other_apps = (other_apps::may_see(cx) && has_all("other apps apple home google home amazon alexa smartthings matter bridge"))
        .then(|| Hit::new(Icon::Named("apps"), OTHER_APPS, "Smart home", |window, cx| other_apps::open(window, cx)));
    let prices = Prices::of(cx).read(cx);
    let is_about_prices = has_all("electricity price power energy use cost");
    let electricity = (is_about_prices && prices.is_there(cx)).then(|| {
        let note = prices.now().map_or_else(|| "Smart home".into(), |now| format!("{} per kWh", now.price));
        Hit::new(Icon::Named(ENERGY), ELECTRICITY, note, |_, cx| show_electricity(cx))
    });
    let automations = AllAutomations::of(cx);
    let automations = automations.read(cx).find(words).into_iter().take(4).map(|one| {
        let id = one.id;
        Hit::new(Icon::Named(AUTOMATION), one.name.clone(), "Automation", move |_, cx| show_automation(id, cx))
    });
    Task::ready(places.into_iter().chain(electricity).chain(network).chain(other_apps).chain(devices).chain(automations).collect())
}

/// A device with its room or the lamp that it controls, and how it is now.
fn hit(device: &Device, house: &House) -> Hit {
    let device = device.clone();
    let how = Some(house::how(&device, region())).filter(|how| !how.is_empty());
    let whole = device.part_of.and_then(|id| house.device(id)).map(|whole| format!("Controls {}", whole.name));
    let note: Vec<String> = whole.or_else(|| house.room_of(&device)).into_iter().chain(how).collect();
    Hit::new(signs::icon(&device), device.name.clone(), note.join(" · "), move |window, cx| {
        controls::open(&device, window, cx);
    })
}

/// A room with the floor that it is on.
fn room_hit(room: &house_model::Room, layout: &Layout) -> Hit {
    let floor = room.floor.and_then(|id| layout.floor(id)).map_or("Room", |floor| &floor.name);
    let place = Place::Room(room.id);
    Hit::new(sign_of(&room.name), room.name.clone(), floor.to_owned(), move |_, cx| show_place(place, cx))
}

fn floor_hit(floor: &Floor) -> Hit {
    let place = Place::Floor(floor.id);
    Hit::new(Icon::Named("door"), floor.name.clone(), "Floor", move |_, cx| show_place(place, cx))
}

/// The same for one that the hub has found.
pub fn shown(thing: &Reference, cx: &App) -> Option<Hit> {
    let house = kept::<House>(cx)?.read(cx);
    if let Some(id) = thing.is("home", "device").or_else(|| thing.is("home", APPLIANCE)) {
        return house.device(id).map(|device| hit(&device, house));
    }
    let layout = house.layout();
    if let Some(id) = thing.is("home", "room") {
        return layout.room(id).map(|room| room_hit(room, &layout));
    }
    layout.floor(thing.is("home", "floor")?).map(floor_hit)
}
