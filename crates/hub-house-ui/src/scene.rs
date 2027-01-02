//! Scenes, such as “Movie night”: how they look among the devices, and the window where people choose what one sets. An
//! automation does the work, which the hub writes from what is chosen here.

use std::rc::Rc;

use gpui_kit::component::{
    input::{InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, MouseButton, Pixels, Role, SharedString, Window, div, px,
};
use hub_app::{Account, AskHub, can_undo, did_not_work, failure};
use hub_client::{
    Session,
    protocol::house::{Command, Device, DeviceKind, HomeScene, InScene, SetScene},
};
use hub_ui::{
    ActiveStyle, Button, Cheer, Choice, Field, FormGroup, FormOption, Icon, Kind, Notice, Picked, Picture, Reachable, Segmented,
    StyledText, Sure, Tone, cheer, close_dialog, close_dialog_then, dialog_buttons, dialog_content, fitting_icon,
    form_block, form_name, form_words, on_off, open_dialog, region,
};
use hub_views::house::{
    self, parts,
    scenes::{as_in, at_first, before, how_in_scene, is_active, set, sets, to_add},
};
use uuid::Uuid;

use crate::{
    arrange::{choice_of_room, may_arrange, named},
    controls::{self, Acts},
    page, signs,
    state::{House, act},
    tile::{MenuOn, maker, menu},
};

const WIDTH: f32 = 480.;
/// The name of a scene that somebody is about to make, and of one that is only for one device.
const EXAMPLES: [&str; 2] = ["Movie night", "Warm evening"];

/// Whether this person can make scenes, and the hub can keep them.
pub fn may_make(cx: &mut App) -> bool {
    may_arrange(cx) && House::of(cx).read(cx).has_scenes()
}

/// What people have chosen for this scene. None for one that comes from elsewhere, such as from a plugin.
pub fn of_device(device: &Device, cx: &mut App) -> Option<HomeScene> {
    let automation = Some(device).filter(|device| device.kind == DeviceKind::Scene).and_then(|it| maker(it, cx))?;
    House::of(cx).read(cx).scene(automation).cloned()
}

/// Opens the window for a new scene, in the room that somebody looks at.
pub fn open_new(room: Option<Uuid>, window: &mut Window, cx: &mut App) {
    let room = room.filter(|room| House::of(cx).read(cx).layout().room(*room).is_some());
    open_dialog("New scene", px(WIDTH), move |window, cx| cx.new(|cx| Form::new(None, room, window, cx)), window, cx);
}

pub fn edit(scene: HomeScene, window: &mut Window, cx: &mut App) {
    open_dialog(
        "Edit scene",
        px(WIDTH),
        |window, cx| cx.new(|cx| Form::new(Some(scene), None, window, cx)),
        window,
        cx,
    );
}

/// Opens the window for a scene with the way that one device is right now, such as the temperature, the fan speed and the
/// airflow of a heat pump.
pub fn open_for(device: &Device, window: &mut Window, cx: &mut App) {
    let all = House::of(cx).read(cx).devices().unwrap_or_default();
    let of_it = parts(device, &all).settings.into_iter().chain([device]).filter_map(at_first).collect::<Vec<_>>();
    let room = device.room_id;
    let form = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut form = Form::new(None, room, window, cx);
            (form.devices, form.with_others, form.is_preset) = (of_it, false, true);
            form.name.update(cx, |name, cx| name.set_placeholder(EXAMPLES[1], window, cx));
            form
        })
    };
    open_dialog("New preset", px(WIDTH), form, window, cx);
}

/// The scenes that set nothing but this device and what belongs to it.
pub fn only_for(device: &Device, cx: &mut App) -> Vec<Device> {
    let all = House::of(cx).read(cx).devices().unwrap_or_default();
    let is_here = |id: Uuid| all.iter().any(|one| one.id == id && one.is_one_with(device));
    let is_only_here = |scene: &HomeScene| {
        scene
            .setup
            .as_ref()
            .is_some_and(|setup| !setup.devices.is_empty() && setup.devices.iter().all(|one| is_here(one.device)))
    };
    let scenes = all.iter().filter(|scene| scene.kind == DeviceKind::Scene);
    scenes.filter(|scene| of_device(scene, cx).is_some_and(|scene| is_only_here(&scene))).cloned().collect()
}

/// Asks first. The devices stay as they are.
pub fn remove(automation: Uuid, name: &str, window: &mut Window, cx: &mut App) {
    let act = move |cx: &mut App| {
        let session = Account::session(cx);
        House::of(cx).update(cx, |_, cx| {
            cx.ask(async move { session.delete_automation(automation).await }, |_, answer, cx| {
                if let Err(error) = answer {
                    did_not_work("Couldn't remove the scene.", &error, cx);
                }
            })
            .detach();
        });
    };
    let words = "Your devices stay as they are. You can restore the scene in Activity.";
    Sure::ask(format!("Remove “{name}”?"), words, "Remove", "Cancel", act, window, cx);
}

/// All scenes of one place beside each other, where there is so much `width`.
pub fn scenes(devices: &[&Device], width: f32) -> Option<Div> {
    /// On a phone, most of them would have a line for themselves.
    const PHONE: f32 = 480.;
    if devices.is_empty() {
        return None;
    }
    let scenes = devices.iter().map(|device| ((*device).clone(), device.name.clone()));
    if width >= PHONE {
        return Some(named_scenes(scenes));
    }
    let scenes = scenes.map(|(device, name)| Scene { device, name, is_in_grid: true });
    Some(div().grid().grid_cols(2).gap(px(10.)).children(scenes))
}

/// The same with other names, such as without that of the device on whose page they are.
pub fn named_scenes(scenes: impl IntoIterator<Item = (Device, String)>) -> Div {
    let scenes = scenes.into_iter().map(|(device, name)| Scene { device, name, is_in_grid: false });
    div().flex().flex_wrap().gap(px(10.)).children(scenes)
}

/// One of them, with an icon that fits its name. Sparks say that it was done, because what it does can be in another room.
#[derive(IntoElement)]
struct Scene {
    device: Device,
    name: String,
    /// Then it's as wide as the others, and a long name gets a second line.
    is_in_grid: bool,
}

impl RenderOnce for Scene {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const ICON: Pixels = px(34.);
        let (device, name, is_in_grid) = (Rc::new(self.device), self.name, self.is_in_grid);
        let (style, id) = (cx.style(), named("scene", device.id));
        let c = &style.colors;
        let done = window.use_keyed_state((ElementId::from(id.clone()), "done"), cx, |_, _| 0_usize);
        let setup = of_device(&device, cx).and_then(|scene| scene.setup);
        let all = setup.as_ref().and_then(|_| House::of(cx).read(cx).devices()).unwrap_or_default();
        // One that a plugin brings says so itself.
        let is_active = setup.as_ref().map_or(device.is_on == Some(true), |scene| is_active(scene, &all));
        let is_on = device.reachable && is_active;
        let says = setup.as_ref().map(|scene| sets(scene, &all, region())).filter(|says| !says.is_empty());
        let sign = sign(&name, px(19.), window, cx);
        let icon = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ICON)
            .rounded_full()
            .bg(if is_on { c.accent.opacity(0.2) } else { c.subtle_hover })
            .child(sign)
            .children(cheer(Cheer::Sparks(c.accent), *done.read(cx), ICON));
        let (clicked, menued, opened) = (device.clone(), device.clone(), device.clone());
        let more = Button::icon_only("more", Icon::More, "More options").kind(Kind::Subtle);
        let more = more.on_click(move |event, window, cx| {
            cx.stop_propagation();
            menu(&opened, MenuOn::Tile, event.position(), window, cx);
        });
        let state = if is_on { ". Active" } else { "" };
        div()
            .id(id.clone())
            .group(id.clone())
            .role(Role::Button)
            .aria_label(format!("{name}{state}"))
            .flex()
            .items_center()
            .gap(px(10.))
            .min_w_0()
            .min_h(px(50.))
            .pl(px(8.))
            .pr(px(6.))
            .py(px(7.))
            .rounded(style.metrics.card_radius)
            .bg(c.card)
            .when(is_on, |this| this.bg(c.accent.opacity(0.1)))
            .when_some(says, |this, says| this.tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx)))
            .child(icon)
            .child(div().text_strong(&style).when(is_in_grid, |this| this.flex_1().min_w_0().line_clamp(2)).child(name))
            .child(div().flex_none().opacity(0.35).group_hover(id, |this| this.opacity(1.)).child(more))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu(&menued, MenuOn::Tile, event.position, window, cx);
            })
            .map(|this| match device.reachable {
                false => this.opacity(0.5),
                true => this
                    .hover(|this| this.bg(if is_on { c.accent.opacity(0.16) } else { c.control_hover }))
                    .active(|this| this.bg(if is_on { c.accent.opacity(0.22) } else { c.subtle_pressed }))
                    .reachable(cx)
                    .on_click(move |_, window, cx| {
                        if start(&clicked, window, cx) {
                            done.update(cx, |done, _| *done += 1);
                        }
                    }),
            })
    }
}

/// The emoji that fits the name, or what stands for all scenes.
fn sign(name: &str, size: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
    // To look for it is too much for every frame.
    let guess =
        window.use_keyed_state(SharedString::from(format!("icon {name}")), cx, |_, _| fitting_icon(name, &[], None));
    match guess.read(cx) {
        Some(emoji) => Picture::new(emoji).size(size).into_any_element(),
        None => Icon::Named("palette").size(size).into_any_element(),
    }
}

/// Starts it, and lets somebody undo that. Returns whether there was something to start.
fn start(device: &Device, window: &mut Window, cx: &mut App) -> bool {
    let Some(command) = house::by_click(device) else { return false };
    let setup = of_device(device, cx).and_then(|scene| scene.setup);
    let all = House::of(cx).read(cx).devices().unwrap_or_default();
    let back = setup.map(|scene| before(&scene, &all)).unwrap_or_default();
    act(device, command, window, cx);
    if !back.is_empty() {
        can_undo(async move |session: Session| bring_back(&session, back).await, cx);
    }
    true
}

async fn bring_back(session: &Session, devices: Vec<(Uuid, Vec<Command>)>) -> Result<(), hub_client::Error> {
    let mut answer = Ok(());
    for (device, commands) in devices {
        for command in commands {
            // One that is offline by now doesn't keep the others from it.
            if let Err(error) = session.use_device(device, &command, false).await {
                answer = Err(error);
            }
        }
    }
    answer
}

struct Form {
    house: Entity<House>,
    known: Option<HomeScene>,
    name: Entity<InputState>,
    room: Option<Uuid>,
    /// Each device the way it will be, in the order in which somebody has added them.
    devices: Vec<Device>,
    /// Shows those as well that aren't in the scene.
    with_others: bool,
    /// For one device and its settings.
    is_preset: bool,
    is_saving: bool,
    trouble: Option<SharedString>,
}

impl Form {
    fn new(known: Option<HomeScene>, room: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let house = House::of(cx);
        cx.observe(&house, |_, _, cx| cx.notify()).detach();
        let setup = known.as_ref().and_then(|known| known.setup.clone()).unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(EXAMPLES[0]).default_value(setup.name.clone()));
        cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        if known.is_none() {
            name.update(cx, |name, cx| name.focus(window, cx));
        }
        let all = house.read(cx).devices().unwrap_or_default();
        let devices = setup.devices.iter().filter_map(|one| {
            let device = all.iter().find(|device| device.id == one.device)?;
            Some(as_in(device, &one.to))
        });
        Self {
            house,
            devices: devices.collect(),
            room: setup.room.or(room),
            with_others: known.is_none(),
            is_preset: false,
            known,
            name,
            is_saving: false,
            trouble: None,
        }
    }

    fn setup(&self, cx: &App) -> SetScene {
        let one = |device: &Device| Some(InScene { device: device.id, to: device.in_scene()? });
        SetScene {
            name: self.name.read(cx).value().trim().to_owned(),
            room: self.room,
            devices: self.devices.iter().filter_map(one).collect(),
        }
    }

    /// What is missing, as long as it can't be saved.
    fn needs(&self, cx: &App) -> Option<&'static str> {
        let setup = self.setup(cx);
        if setup.name.is_empty() {
            return Some("Enter a name");
        }
        if setup.devices.is_empty() {
            return Some("Select at least one device");
        }
        let before = self.known.as_ref().and_then(|known| known.setup.as_ref());
        (before == Some(&setup)).then_some("Nothing is different")
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving || self.needs(cx).is_some() {
            return;
        }
        (self.is_saving, self.trouble) = (true, None);
        cx.notify();
        let (setup, automation) = (self.setup(cx), self.known.as_ref().map(|known| known.automation));
        let session = Account::session(cx);
        let save = async move { session.set_scene(automation, &setup).await };
        cx.ask_in(window, save, |this, answer, window, cx| {
            this.is_saving = false;
            match answer {
                Ok(_) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn toggle(&mut self, id: Uuid, cx: &mut Context<Self>) {
        match self.devices.iter().position(|device| device.id == id) {
            Some(at) => drop(self.devices.remove(at)),
            None => self.devices.extend(self.house.read(cx).device(id).as_ref().and_then(at_first)),
        }
        self.trouble = None;
        cx.notify();
    }

    /// The devices that are in it or can be, as they are sorted in the rooms of the home.
    fn groups(&self, cx: &mut Context<Self>) -> Vec<FormGroup> {
        let house = self.house.read(cx);
        let (all, layout) = (house.devices().unwrap_or_default(), house.layout());
        let is_in = |id: Uuid| self.devices.iter().find(|device| device.id == id);
        // One that can't be in a new scene any more stays until somebody takes it out.
        let mut left: Vec<&Device> = self.devices.iter().collect();
        let mut groups = Vec::new();
        for (name, devices) in to_add(&all, &layout, &[]) {
            let shown: Vec<&Device> =
                devices.into_iter().filter(|device| self.with_others || is_in(device.id).is_some()).collect();
            left.retain(|one| !shown.iter().any(|device| device.id == one.id));
            let rows: Vec<_> = shown.into_iter().map(|device| self.row(device, is_in(device.id), cx)).collect();
            if !rows.is_empty() {
                let has_rooms = !layout.rooms.is_empty();
                let title = name.unwrap_or_else(|| if has_rooms { "Not in a room" } else { "Devices" }.to_owned());
                groups.push(FormGroup::new().title(title).children(rows));
            }
        }
        if !left.is_empty() {
            let rows: Vec<_> = left.into_iter().map(|device| self.row(device, Some(device), cx)).collect();
            groups.push(FormGroup::new().title("Other devices").children(rows));
        }
        groups
    }

    /// One device, and what it will be like if it's in the scene.
    fn row(&self, device: &Device, in_scene: Option<&Device>, cx: &mut Context<Self>) -> Div {
        let id = device.id;
        let toggle = cx.listener(move |this: &mut Self, (): &(), _, cx| this.toggle(id, cx));
        let this = cx.weak_entity();
        let change = move |command: &Command, cx: &mut App| {
            _ = this.update(cx, |this, cx| {
                if let Some(shown) = this.devices.iter_mut().find(|one| one.id == id) {
                    set(shown, command);
                    this.trouble = None;
                    cx.notify();
                }
            });
        };
        to_set(device, device.name.clone(), in_scene, move |window, cx| toggle(&(), window, cx), change, cx)
    }
}

/// One device in a form, what it will be like if somebody has ticked it, and the controls to choose that. Only what is
/// chosen here changes, and not the device.
pub fn to_set(
    device: &Device,
    name: String,
    chosen: Option<&Device>,
    toggle: impl Fn(&mut Window, &mut App) + 'static,
    change: impl Fn(&Command, &mut App) + 'static,
    cx: &App,
) -> Div {
    let id = device.id;
    let words = chosen.map(|shown| how_in_scene(shown, region())).unwrap_or_default();
    let option = FormOption::new(named("in-scene", id), name)
        .text(words)
        .picture(signs::icon(chosen.unwrap_or(device)).size(px(20.)).flex_none())
        .ticked(chosen.is_some())
        .on_click(move |_, window, cx| toggle(window, cx));
    let Some(shown) = chosen else { return div().child(option) };
    let acts: Acts = Rc::new(move |_, command, _, cx| change(&command, cx));
    let option = option.children(beside(shown, &acts, cx).map(|it| div().occlude().child(it)));
    let mut below: Vec<AnyElement> = Vec::new();
    if shown.is_on == Some(true) && shown.kind != DeviceKind::Climate {
        below.extend(controls::level(shown, &acts, &cx.style()).map(IntoElement::into_any_element));
        if shown.kind == DeviceKind::Light {
            below.extend(controls::light(shown, &acts));
        }
        below.extend(opens(shown, &acts));
    }
    let below = (!below.is_empty()).then(|| form_block().flex().flex_col().gap(px(14.)).children(below));
    div().child(option).children(below.map(|below| div().id(named("sets", id)).child(below)))
}

/// What a TV shows once it's on: one of its apps or inputs.
fn opens(device: &Device, acts: &Acts) -> Option<AnyElement> {
    let all = |command: &'static str, names: &[String]| {
        let names = if device.can(command) { names } else { &[] };
        names.iter().map(|name| Command::to(command, name.clone())).collect::<Vec<_>>()
    };
    if device.kind != DeviceKind::Media || !device.can("on") {
        return None;
    }
    let all = [all("app", &device.details.apps), all("mode", &device.details.modes)].concat();
    let now = device.in_scene()?.into_iter().next()?;
    let now = all.iter().position(|one| *one == now).map_or(0, |index| index + 1);
    let names = all.iter().filter_map(|one| Some(SharedString::from(one.to.as_str()?.to_owned())));
    let options = [SharedString::from("Nothing")].into_iter().chain(names).map(Picked::from).collect();
    let (of, acts) = (device.clone(), acts.clone());
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        let command = index.checked_sub(1).map_or_else(|| Command::new("on"), |index| all[index].clone());
        acts(&of, command, window, cx);
    };
    let choice = Choice::new(named("opens", device.id), options, Some(now)).label("Opens").on_pick(pick);
    // As wide as the slider above it.
    Some(div().mx(px(-11.)).child(choice).into_any_element())
}

/// What stands at the end of the row: on and off, open and closed, the mode or the temperature.
fn beside(device: &Device, acts: &Acts, cx: &App) -> Option<AnyElement> {
    let does = |name: &'static str| {
        let (of, acts) = (device.clone(), acts.clone());
        move |window: &mut Window, cx: &mut App| acts(&of, Command::new(name), window, cx)
    };
    let may = |command: &str| device.can(command) && !device.is_careful(command);
    let one_of = |words: [&'static str; 2], [first, second]: [&'static str; 2], is_second: bool| {
        let (first, second) = (does(first), does(second));
        let pick = move |index: usize, window: &mut Window, cx: &mut App| match index {
            0 => first(window, cx),
            _ => second(window, cx),
        };
        Segmented::of(named("either", device.id), words.map(SharedString::from).into(), is_second.into(), pick)
            .into_any_element()
    };
    let is_on = device.is_on == Some(true);
    match device.kind {
        DeviceKind::Climate => {
            let is_off = device.mode.as_deref() == Some("off");
            let mode = controls::mode(device, acts).map(IntoElement::into_any_element);
            let target = (!is_off).then(|| controls::stepper(device, acts, cx)).flatten();
            Some(div().flex().items_center().gap(px(8.)).children(mode).children(target).into_any_element())
        }
        DeviceKind::Setting if device.can("mode") => controls::mode(device, acts).map(IntoElement::into_any_element),
        DeviceKind::Cover if may("open") && may("close") => Some(one_of(["Closed", "Open"], ["close", "open"], is_on)),
        DeviceKind::Media if may("play") && may("pause") && !may("on") => {
            Some(one_of(["Paused", "Playing"], ["pause", "play"], device.state.as_deref() == Some("playing")))
        }
        DeviceKind::Vacuum if may("start") && may("dock") => {
            Some(one_of(["Docked", "Cleaning"], ["dock", "start"], is_on))
        }
        _ if may("on") && may("off") => {
            let (on, off) = (does("on"), does("off"));
            let switch = on_off(named("on", device.id), device.name.clone(), is_on, cx, move |is_on, window, cx| {
                if is_on { on(window, cx) } else { off(window, cx) }
            });
            Some(switch.into_any_element())
        }
        _ => None,
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let remove = self.known.as_ref().map(|known| {
            let automation = known.automation;
            let name = known.setup.as_ref().map_or_else(|| "Scene".to_owned(), |setup| setup.name.clone());
            let ask = Button::new("remove", "Remove").icon(Icon::Delete).kind(Kind::Subtle);
            let ask = ask.on_click(move |_, window, cx| {
                let name = name.clone();
                close_dialog_then(window, cx, move |window, cx| remove(automation, &name, window, cx));
            });
            ask.into_any_element()
        });
        let around = div().flex().flex_col().gap(px(14.));
        // Somebody has had more in mind than there is to choose here.
        if let Some(HomeScene { automation, setup: None }) = self.known {
            let words = "The automation of this scene was changed and does more than what you can choose here. Tell the \
                assistant what should be different.";
            let words = div().text_body(&style).child(words);
            let show = Button::new("show", "Show automation").primary().on_click(move |_, window, cx| {
                page::show_automation(automation, cx);
                close_dialog(window, cx);
            });
            return around.child(dialog_content(words, window, cx)).child(dialog_buttons(show, cancel, remove, cx));
        }
        let layout = self.house.read(cx).layout();
        let this = cx.weak_entity();
        let room = choice_of_room(&layout, self.room, move |room, _, cx| {
            _ = this.update(cx, |this, cx| {
                this.room = room;
                cx.notify();
            });
        });
        let name = self.name.read(cx).value();
        let sign =
            sign(if name.is_empty() { EXAMPLES[usize::from(self.is_preset)] } else { &name }, px(22.), window, cx);
        let sign = div().flex().flex_none().items_center().justify_center().size(px(34.)).child(sign);
        let about = FormGroup::new().child(form_name(sign, Field::new(&self.name, "Name"))).children(room);
        let groups = self.groups(cx);
        let words = match groups.is_empty() {
            true => "No device can be in a scene yet. Add a lamp, a smart plug or a thermostat",
            false if self.is_preset => {
                "Select what this preset sets. It starts with how the device is now, and nothing changes until you start \
                the preset."
            }
            false => {
                "Select devices and choose how each of them will be. They start with how they are now, and only \
                change when you start the scene."
            }
        };
        let others = (!self.with_others).then(|| {
            let add = Button::new("others", "Add devices").icon(Icon::Add).kind(Kind::Subtle);
            let add = add.on_click(cx.listener(|this, _, _, cx| {
                this.with_others = true;
                cx.notify();
            }));
            div().flex().child(add)
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't save it").text(words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(about)
            .child(form_words(words, cx))
            .children(groups)
            .children(others)
            .children(trouble);
        let save = Button::new("save", "Save").primary().needs(self.needs(cx)).busy(self.is_saving);
        let save = save.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        around.child(dialog_content(content, window, cx)).child(dialog_buttons(save, cancel, remove, cx))
    }
}
