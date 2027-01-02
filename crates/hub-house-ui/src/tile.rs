//! A device among others. A click switches it, and dragging along it makes it brighter, louder or wider open. Everything
//! else is behind the three dots, or a click with the right button.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, BoxShadow, ClickEvent, Context, DragMoveEvent, Empty, MouseButton, Pixels, Point,
    Role, SharedString, Task, Window, canvas, div, linear_color_stop, linear_gradient, px, relative,
};
use hub_app::{OnDesktop, is_on_desktop, show_on_desktop, show_on_desktop_words};
use hub_client::protocol::house::{ChangeDevice, Command, Device, DeviceKind, Room};
use hub_ui::{
    ActiveStyle, AskName, Button, Icon, Kind, Picked, Reachable, StyledText, legible,
    motion::{self, Appears},
    open_menu, paper, region,
};
use hub_views::house::{self, groups, step};
use uuid::Uuid;

use crate::{
    add, appliance,
    arrange::{OTHER_ROOMS, may_arrange},
    automations::AllAutomations,
    controls, cover, page, scene, signs,
    state::{House, act},
};

const HIGH: f32 = 112.;
const LEAST: f32 = 164.;
const GAP: f32 = 10.;
const ROUND: f32 = 12.;

/// Tiles beside and below each other, as many in a row as there is room for.
#[derive(IntoElement)]
pub struct Tiles {
    id: SharedString,
    devices: Vec<Device>,
    width: Option<f32>,
}

impl Tiles {
    pub fn new(id: impl Into<SharedString>, devices: Vec<Device>) -> Self {
        Self { id: id.into(), devices, width: None }
    }

    /// Who knows how wide they are says so. Then they are right at once, also while somebody makes the window narrower.
    pub fn as_wide_as(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
}

fn columns(width: f32) -> u16 {
    (((width + GAP) / (LEAST + GAP)).floor() as u16).clamp(1, 8)
}

impl RenderOnce for Tiles {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tiles = |count: u16| {
            let tiles = self.devices.into_iter().map(|device| DeviceTile { device });
            div().w_full().grid().grid_cols(count).gap(px(GAP)).children(tiles)
        };
        if let Some(width) = self.width {
            return tiles(columns(width));
        }
        // How many fit is known once it has been laid out. Until then this is a good guess.
        let room = window.use_keyed_state(SharedString::from(format!("{} room", self.id)), cx, |_, _| 3_u16);
        let count = *room.read(cx);
        let measure = canvas(
            move |bounds, _, cx| {
                let fits = columns(bounds.size.width.as_f32());
                if fits != count {
                    // While a window is drawn, it does not hear that it has to be drawn again.
                    let room = room.clone();
                    cx.defer(move |cx| {
                        room.update(cx, |room, cx| {
                            *room = fits;
                            cx.notify();
                        });
                    });
                }
            },
            |_, (), _, _| {},
        );
        div().relative().w_full().child(measure.absolute().inset_0()).child(tiles(count))
    }
}

#[derive(IntoElement)]
struct DeviceTile {
    device: Device,
}

/// A tile that somebody drags along.
struct Slides {
    device: Uuid,
    /// How much there was when they began, and where that was.
    level: f32,
    from: Cell<Option<Pixels>>,
}

/// So that nothing is shown under the pointer.
impl Render for Slides {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Whether somebody can move it without being asked every time.
fn slides(device: &Device) -> bool {
    device.reachable && device.can("level") && !device.is_careful("level")
}

impl RenderOnce for DeviceTile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let device = Rc::new(self.device);
        let id = device.id;
        let key = SharedString::from(format!("device {id}"));
        let is_on = device.is_on == Some(true) && device.reachable;
        let tint = signs::tint(&device, &style);
        let trouble = House::of(cx).read(cx).trouble(id);
        let said: SharedString = trouble.clone().unwrap_or_else(|| house::how_beside(&device, region()).into());
        // Only what has a level fills up. Music that is paused is as loud as before, which says nothing.
        let level = device.level.filter(|_| is_on && device.can("level")).unwrap_or(0.) as f32 / 100.;
        // A lamp shines on what is around it.
        let reach = if style.dark { 0.2 } else { 0.28 };
        let shines = match is_on && device.kind == DeviceKind::Light {
            true if device.level.is_some() => reach * level.max(0.3),
            true => reach * 0.8,
            false => 0.,
        };
        let shines = motion::follow(SharedString::from(format!("{key} shines")), shines, motion::USUAL, window, cx);
        let sign = cover::badge(&device, px(34.), cx);
        let tools = div().h(px(30.)).flex().items_center().gap(px(2.)).children(tools(&device, cx));
        let name = div().text_strong(&style).child(device.name.clone());
        let text = div().relative().flex().flex_col().map(|this| match said.is_empty() {
            // Then the name can have both lines. All names begin at the same height, and a second line of a name is a little
            // higher than what stands there otherwise.
            true => this
                .h(style.metrics.body.line + style.metrics.caption.line)
                .child(name.flex_none().line_clamp(2).text_ellipsis()),
            false => this.child(name.truncate()).child(
                div().text_caption(&style).truncate().child(said.clone()).text_color(match &trouble {
                    Some(_) => c.critical,
                    None => c.text_secondary,
                }),
            ),
        });

        let (clicked, menued) = (device.clone(), device.clone());
        let radius = px(ROUND);
        let is_lit = is_on && !signs::rests(&device);
        // By night its words are light, and a warm white lamp would leave too little between them and the tile.
        let shine = if style.dark { legible(tint, gpui_kit::white(), 4.) } else { tint };
        let ground = div().absolute().inset_0().rounded(radius).overflow_hidden().child(paper(radius)).child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(shine.opacity(0.15))
                .shown(SharedString::from(format!("{key} lit")), is_lit),
        );
        let fill = div().absolute().top_0().bottom_0().left_0().rounded(radius).with_spring(
            SharedString::from(format!("{key} fill")),
            motion::level(cx).to(level),
            move |this, t| {
                let share = t.clamp(0., 1.);
                let (from, to) = (shine.opacity(0.2), shine.opacity(0.42));
                this.w(relative(share)).opacity((share * 12.).min(1.)).bg(linear_gradient(
                    90.,
                    linear_color_stop(from, 0.),
                    linear_color_stop(to, 1.),
                ))
            },
        );
        div()
            .id(key.clone())
            .group(key.clone())
            .role(Role::Button)
            .aria_label(format!("{}. {}", device.name, trouble.unwrap_or_else(|| house::how(&device, region()).into())))
            .relative()
            .h(px(HIGH))
            .min_w_0()
            .rounded(radius)
            .when(shines > 0., |this| {
                this.shadow(vec![BoxShadow::new(px(0.), px(3.), tint.opacity(shines)).blur_radius(px(16.))])
            })
            .when(!device.reachable, |this| this.opacity(0.55))
            .reachable(cx)
            .on_click(move |_: &ClickEvent, window, cx| match house::by_click(&clicked) {
                Some(command) if clicked.reachable => act(&clicked, command, window, cx),
                _ => controls::open(&clicked, window, cx),
            })
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu(&menued, MenuOn::Tile, event.position, window, cx);
            })
            .when(slides(&device), |this| {
                let start = device.level.filter(|_| is_on).unwrap_or(0.) as f32 / 100.;
                this.on_drag(Slides { device: id, level: start, from: Cell::new(None) }, |_, _, _, cx| {
                    cx.new(|_| Empty)
                })
                .on_drag_move(move |event: &DragMoveEvent<Slides>, _, cx| {
                    let slides = event.drag(cx);
                    if slides.device != id {
                        return;
                    }
                    let x = event.event.position.x;
                    let from = slides.from.get().unwrap_or(x);
                    slides.from.set(Some(from));
                    // It moves along with the pointer, wherever that began, so touching it changes nothing yet.
                    let share = slides.level + (x - from).as_f32() / event.bounds.size.width.as_f32().max(1.);
                    House::of(cx).update(cx, |house, cx| house.slide(id, share, cx));
                })
            })
            .child(ground)
            .child(fill)
            .child(div().absolute().inset_0().rounded(radius).hover(|this| this.bg(c.subtle_hover.opacity(0.03))))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .p(px(12.))
                    .child(div().flex().justify_between().items_start().child(sign).child(tools))
                    .child(text),
            )
    }
}

/// What a click on the tile does not do, but people want often.
fn tools(device: &Rc<Device>, cx: &App) -> Vec<AnyElement> {
    let id = device.id;
    let button = |name: &'static str, icon: &'static str, words: &'static str, command: Command| {
        let device = device.clone();
        let key = SharedString::from(format!("{name} {id}"));
        div().child(Button::icon_only(key, Icon::Named(icon), words).kind(Kind::Subtle).on_click(
            move |_, window, cx| {
                cx.stop_propagation();
                act(&device, command.clone(), window, cx);
            },
        ))
    };
    let mut tools = Vec::new();
    if device.reachable {
        match device.kind {
            DeviceKind::Climate | DeviceKind::Setting if device.can("target") && device.target.is_some() => {
                let colder = button("less", "minus", "Decrease", step(device, -1.));
                let warmer = button("more", "add", "Increase", step(device, 1.));
                let style = cx.style();
                let target = house::measure(device.target.unwrap_or_default(), device.unit.as_deref(), region());
                tools.push(colder.into_any_element());
                tools.push(div().text_strong(&style).child(target).into_any_element());
                tools.push(warmer.into_any_element());
                return tools;
            }
            DeviceKind::Setting if let Some(mode) = controls::mode(device, &controls::at_once()) => {
                tools.push(div().min_w_0().child(mode).into_any_element());
                return tools;
            }
            DeviceKind::Media if device.can("next") && device.state.as_deref() == Some("playing") => {
                tools.push(button("next", "skip-next", "Next", Command::new("next")).into_any_element());
            }
            _ => {}
        }
    }
    let of = device.clone();
    let more = Button::icon_only(SharedString::from(format!("controls {id}")), Icon::More, "More")
        .kind(Kind::Subtle)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            controls::open(&of, window, cx);
        });
    // Most of the time nobody needs it, and then it is only noise.
    let key = SharedString::from(format!("device {id}"));
    tools.push(div().opacity(0.35).group_hover(key, |this| this.opacity(1.)).child(more).into_any_element());
    tools
}

/// Where somebody opens the menu of a device.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MenuOn {
    Tile,
    /// Its controls or its details, which have buttons for each other.
    Page,
}

/// Everything about a device that has nothing to do with how it is.
pub fn menu(device: &Device, on: MenuOn, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    type Does = fn(&Device, Point<Pixels>, &mut Window, &mut App);
    let mut options: Vec<(Picked, Does)> = Vec::new();
    let scene = scene::of_device(device, cx).filter(|_| may_arrange(cx));
    if scene.is_some() {
        options.push((Picked::from("Edit scene").icon(Icon::Edit), |device, _, window, cx| {
            if let Some(scene) = scene::of_device(device, cx) {
                scene::edit(scene, window, cx);
            }
        }));
    }
    if on == MenuOn::Tile && device.kind != DeviceKind::Scene {
        options.push((Picked::from("All controls").icon(Icon::Named("adjust")), |device, _, window, cx| {
            controls::open(device, window, cx);
        }));
        if device.details.inside.is_some() {
            options.push((Picked::from("Details").icon(Icon::Info), |device, _, _, cx| page::show_details(device, cx)));
        }
    }
    if maker(device, cx).is_some() {
        options.push((Picked::from("Show automation").icon(Icon::Named("automation")), |device, _, _, cx| {
            if let Some(automation) = maker(device, cx) {
                page::show_automation(automation, cx);
            }
        }));
    }
    // What controls a lamp is shown on the page of the lamp, and moves along with it.
    let is_part = device.part_of.is_some();
    if !is_part {
        let is_there = is_on_desktop(&OnDesktop::Device(device.id), cx);
        let show = Picked::from(show_on_desktop_words(cx)).icon(Icon::Named("computer")).chosen(is_there);
        options.push((show, |device, _, _, cx| {
            let widget = OnDesktop::Device(device.id);
            show_on_desktop(&widget, !is_on_desktop(&widget, cx), cx);
        }));
    }
    // The name of a virtual device is in the code of its automation.
    let is_made = device.details.made_by.is_some();
    if !is_made {
        options.push((Picked::from("Rename").icon(Icon::Named("rename")).divided(), |device, _, window, cx| {
            rename(device, window, cx);
        }));
    }
    if !is_part {
        let move_it = Picked::from("Move to another room").icon(Icon::Named("door"));
        let move_it = if is_made { move_it.divided() } else { move_it };
        options.push((move_it, |device, place, window, cx| ask_room(device, false, place, window, cx)));
        if has_parts(device, cx) {
            // Such as one button of a switch, which turns on the lamp in the next room.
            let only = Picked::from("Move only this part").icon(Icon::Named("move"));
            options.push((only, |device, place, window, cx| ask_room(device, true, place, window, cx)));
        }
        let (words, icon) = if device.hidden { ("Unhide", Icon::Eye) } else { ("Hide", Icon::Named("eye-off")) };
        options.push((Picked::from(words).icon(icon), |device, _, _, cx| {
            change(device.id, ChangeDevice { hidden: Some(!device.hidden), ..Default::default() }, cx);
        }));
    }
    if scene.is_some() {
        options.push((Picked::from("Remove scene").icon(Icon::Delete).divided(), |device, _, window, cx| {
            if let Some(automation) = maker(device, cx) {
                scene::remove(automation, &device.name, window, cx);
            }
        }));
    }
    if appliance::can_show_as(device, cx) {
        let show = Picked::from("Show as lamp or appliance").icon(Icon::Named("idea")).divided();
        options.push((show, |device, _, window, cx| appliance::open_new(Some(device), None, window, cx)));
    }
    if is_part && may_arrange(cx) {
        let whole = device.part_of.and_then(|id| House::of(cx).read(cx).device(id));
        let name = whole.map_or_else(|| "appliance".into(), |whole| whole.name);
        let take = Picked::from(format!("Remove from {name}")).icon(Icon::Named("unlink")).divided();
        options.push((take, |device, _, _, cx| appliance::take_out(device.id, cx)));
    }
    if device.is_appliance() && may_arrange(cx) {
        let noun = house::noun(device.kind);
        let edit = Picked::from(format!("Edit {noun}")).icon(Icon::Edit).divided();
        options.push((edit, |device, _, window, cx| appliance::edit(device, window, cx)));
        let remove = Picked::from(format!("Remove {noun}")).icon(Icon::Delete);
        options.push((remove, |device, _, _, cx| appliance::remove(device, cx)));
    }
    if device.is_matter() && add::may_add(cx) {
        let share = Picked::from("Share with another app").icon(Icon::Named("share")).divided();
        options.push((share, |device, _, window, cx| add::share(device, window, cx)));
    }
    if device.is_direct() && add::may_add(cx) {
        let remove = Picked::from("Remove device").icon(Icon::Delete);
        let remove = if device.is_matter() { remove } else { remove.divided() };
        options.push((remove, |device, _, window, cx| add::remove(device, window, cx)));
    }
    if House::of(cx).read(cx).is_own(device.id) {
        // It's nowhere else, and its name is in the code.
        options.truncate(1);
    }
    let (options, does): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let device = device.clone();
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(does) = does.get(index) {
            does(&device, place, window, cx);
        }
    };
    open_menu(place, options, pick, window, cx);
}

/// The automation that makes a virtual device.
pub fn maker(device: &Device, cx: &mut App) -> Option<Uuid> {
    let file = device.details.made_by.as_deref()?;
    AllAutomations::of(cx).read(cx).in_file(file).map(|one| one.id)
}

pub fn change(id: Uuid, change: ChangeDevice, cx: &mut App) {
    House::of(cx).update(cx, |house, cx| house.change(id, change, cx));
}

pub fn rename(device: &Device, window: &mut Window, cx: &mut App) {
    let (id, name) = (device.id, device.name.clone());
    let rename = move |name: String, cx: &mut App| {
        change(id, ChangeDevice { name: Some(name), ..Default::default() }, cx);
        Task::ready(Ok(()))
    };
    AskName::new("Rename device", "Name", "Rename").now(name).ask(rename, |(), _, _| {}, window, cx);
}

/// Whether other parts of the same device are on the page as well.
fn has_parts(device: &Device, cx: &mut App) -> bool {
    let is_part = |other: &Device| {
        other.id != device.id && !other.minor && !other.hidden && other.part_of.is_none() && other.is_one_with(device)
    };
    House::of(cx).read(cx).devices().is_some_and(|all| all.iter().any(is_part))
}

/// One of the rooms that there are, or a new one.
fn ask_room(device: &Device, only_this_part: bool, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let (id, now) = (device.id, device.room_id);
    let house = House::of(cx).read(cx);
    let (layout, may_add) = (house.layout(), add::may_add(cx));
    let mut options = Vec::new();
    let mut rooms: Vec<Room> = Vec::new();
    for (floor, on) in groups(&layout) {
        for (index, room) in on.into_iter().enumerate() {
            let option = Picked::from(room.name.clone()).chosen(now == Some(room.id));
            let heading = match floor {
                Some(floor) => floor.name.clone(),
                None if layout.floors.is_empty() => String::new(),
                None => OTHER_ROOMS.to_owned(),
            };
            let begins = index == 0 && !heading.is_empty();
            options.push(if begins { option.heading(heading) } else { option });
            rooms.push(room.clone());
        }
    }
    #[derive(Clone, Copy)]
    enum Else {
        New,
        None,
    }
    let mut others = Vec::new();
    if may_add {
        others.push(Else::New);
        options.push(Picked::from("New room").icon(Icon::Add).divided());
    }
    if now.is_some() {
        others.push(Else::None);
        let none = Picked::from("No room");
        options.push(if may_add { none } else { none.divided() });
    }
    let to = move |name: String, room: Option<Uuid>| ChangeDevice {
        room: Some(name),
        room_id: room,
        only_this_part,
        ..Default::default()
    };
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        if let Some(room) = rooms.get(index) {
            // A hub that knows no ids goes by the name.
            return change(id, to(room.name.clone(), Some(room.id)), cx);
        }
        match others.get(index - rooms.len()) {
            Some(Else::None) => change(id, to(String::new(), None), cx),
            Some(Else::New) => {
                let go = move |room: String, cx: &mut App| {
                    change(id, to(room, None), cx);
                    Task::ready(Ok(()))
                };
                AskName::new("New room", "Name", "Create").ask(go, |(), _, _| {}, window, cx);
            }
            None => {}
        }
    };
    // The menu before it is still closing.
    window.defer(cx, move |window, cx| open_menu(place, options, pick, window, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_tiles_as_fit() {
        assert_eq!((columns(100.), columns(340.), columns(860.)), (1, 2, 5));
    }
}
