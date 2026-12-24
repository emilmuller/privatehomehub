//! A device among others. A click switches it, and dragging along it makes it brighter, louder or wider open. Everything
//! else is behind the three dots, or a click with the right button.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, BoxShadow, ClickEvent, Context, DragMoveEvent, Empty, Hsla, MouseButton, Pixels,
    Point, Role, SharedString, SpringAnimation, Window, black, canvas, div, linear_color_stop, linear_gradient, px,
    relative,
};
use hub_client::protocol::house::{ChangeDevice, Command, Device, DeviceKind};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, NameForm, Picked, StyledText, ask_name, close_dialog,
    motion::{GLIDE, TOUCH},
    open_menu, paper,
};
use uuid::Uuid;

use crate::{
    controls,
    state::{House, act},
    words,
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
    device.reachable && device.can("level") && !device.needs_care("level")
}

impl RenderOnce for DeviceTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let device = Rc::new(self.device);
        let id = device.id;
        let key = SharedString::from(format!("device {id}"));
        let is_on = device.is_on == Some(true) && device.reachable;
        let tint = words::tint(&device, &style);
        let trouble = House::of(cx).read(cx).trouble(id);
        let said: SharedString = trouble.clone().unwrap_or_else(|| words::how(&device).into());
        // Only what has a level fills up. Music that is paused is as loud as before, which says nothing.
        let level = device.level.filter(|_| is_on && device.can("level")).unwrap_or(0.) as f32 / 100.;
        // A heater that has nothing to do is on, but no reason to look there.
        let rests = is_on && device.kind == DeviceKind::Climate && !words::is_busy(&device);

        let on_tint = c.clone();
        let sign = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(34.))
            .rounded_full()
            .map(|this| match is_on {
                true if rests => this.bg(tint.opacity(0.18)).text_color(tint),
                true => this.bg(tint).text_color(ink_on(tint)),
                false => this.bg(c.subtle_hover).text_color(on_tint.text_secondary),
            })
            .child(words::icon(&device).size(px(18.)).plain());
        let tools = div().flex().items_center().gap(px(2.)).children(tools(&device, cx));
        let text = div()
            .relative()
            .flex()
            .flex_col()
            .child(div().text_strong(&style).truncate().child(device.name.clone()))
            .child(
                div()
                    .text_caption(&style)
                    .truncate()
                    .map(|this| match &trouble {
                        Some(_) => this.text_color(c.critical),
                        None => this.text_color(c.text_secondary),
                    })
                    // It keeps its line, so that all names stand at the same height.
                    .child(if said.is_empty() { "\u{a0}".into() } else { said.clone() }),
            );

        let (clicked, menued) = (device.clone(), device.clone());
        let radius = px(ROUND);
        let lit = if is_on && !rests { 1.0_f32 } else { 0. };
        let ground = div().absolute().inset_0().rounded(radius).overflow_hidden().child(paper(radius)).child(
            div().absolute().inset_0().rounded(radius).with_spring(
                SharedString::from(format!("{key} lit")),
                SpringAnimation::new(TOUCH).to(lit),
                move |this, t| this.bg(tint.opacity(0.15 * t.clamp(0., 1.))),
            ),
        );
        let fill = div().absolute().top_0().bottom_0().left_0().rounded(radius).with_spring(
            SharedString::from(format!("{key} fill")),
            SpringAnimation::new(GLIDE).to(level),
            move |this, t| {
                let share = t.clamp(0., 1.);
                let (from, to) = (tint.opacity(0.2), tint.opacity(0.42));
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
            .aria_label(format!("{}. {said}", device.name))
            .relative()
            .h(px(HIGH))
            .min_w_0()
            .rounded(radius)
            .cursor_pointer()
            .when(is_on && device.kind == DeviceKind::Light, |this| {
                // It shines on what is around it.
                let reach = if style.dark { 0.2 } else { 0.28 };
                this.shadow(vec![
                    BoxShadow::new(
                        px(0.),
                        px(3.),
                        tint.opacity(reach * if device.level.is_some() { level.max(0.3) } else { 0.8 }),
                    )
                    .blur_radius(px(16.)),
                ])
            })
            .when(!device.reachable, |this| this.opacity(0.55))
            .on_click(move |_: &ClickEvent, window, cx| match words::by_click(&clicked) {
                Some(command) if clicked.reachable => act(&clicked, command, window, cx),
                _ => controls::open(&clicked, window, cx),
            })
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu(&menued, event.position, window, cx);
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

/// Dark on what shines, and light on what does not.
pub fn ink_on(color: Hsla) -> Hsla {
    let light = color.to_rgb();
    let light = 0.299 * light.r + 0.587 * light.g + 0.114 * light.b;
    if light > 0.55 { black().opacity(0.78) } else { gpui_kit::white() }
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
                let colder = button("less", "minus", "Less", step(device, -1.));
                let warmer = button("more", "add", "More", step(device, 1.));
                let style = cx.style();
                let target = words::measure(device.target.unwrap_or_default(), device.unit.as_deref());
                tools.push(colder.into_any_element());
                tools.push(div().text_strong(&style).child(target).into_any_element());
                tools.push(warmer.into_any_element());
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

/// One step more or less, within the limits of the device.
pub fn step(device: &Device, turns: f64) -> Command {
    let details = &device.details;
    let step = details.step.filter(|step| *step > 0.).unwrap_or(0.5);
    let (least, most) = (details.least.unwrap_or(f64::MIN), details.most.unwrap_or(f64::MAX));
    let now = device.target.unwrap_or_default();
    // Steps of 0.1 would add up to something like 20.700000000000003.
    let next = ((now + step * turns) / step).round() * step;
    Command::to("target", ((next * 1000.).round() / 1000.).clamp(least, most))
}

/// Everything about a device that has nothing to do with how it is.
pub fn menu(device: &Device, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let options = vec![
        Picked::from("Everything it can do").icon(Icon::Named("adjust")),
        Picked::from("Rename").icon(Icon::Named("rename")).divided(),
        Picked::from("Move to another room").icon(Icon::Named("door")),
        Picked::from(if device.hidden { "Show it again" } else { "Hide" }).icon(if device.hidden {
            Icon::Eye
        } else {
            Icon::Named("eye-off")
        }),
    ];
    let device = device.clone();
    let pick = move |index, window: &mut Window, cx: &mut App| match index {
        0 => controls::open(&device, window, cx),
        1 => rename(&device, window, cx),
        2 => ask_room(&device, place, window, cx),
        _ => change(device.id, ChangeDevice { hidden: Some(!device.hidden), ..Default::default() }, cx),
    };
    open_menu(place, options, pick, window, cx);
}

pub fn change(id: Uuid, change: ChangeDevice, cx: &mut App) {
    House::of(cx).update(cx, |house, cx| house.change(id, change, cx));
}

pub fn rename(device: &Device, window: &mut Window, cx: &mut App) {
    let (id, name) = (device.id, device.name.clone());
    let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
        NameForm::new("Name", "Rename", window, cx, move |name, window, cx| {
            close_dialog(window, cx);
            change(id, ChangeDevice { name: Some(name), ..Default::default() }, cx);
        })
        .starting_with(&name, window, cx)
    };
    ask_name("Rename", make, window, cx);
}

/// One of the rooms that there are, or a new one.
pub fn ask_room(device: &Device, place: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let id = device.id;
    let rooms = House::of(cx).read(cx).rooms();
    let mut options: Vec<Picked> =
        rooms.iter().map(|room| Picked::from(room.clone()).chosen(device.room.as_ref() == Some(room))).collect();
    options.push(Picked::from("Another room").icon(Icon::Add).divided());
    if device.room.is_some() {
        options.push(Picked::from("In no room"));
    }
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        let to = |room: String| ChangeDevice { room: Some(room), ..Default::default() };
        if let Some(room) = rooms.get(index) {
            change(id, to(room.clone()), cx);
        } else if index > rooms.len() {
            change(id, to(String::new()), cx);
        } else {
            let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
                NameForm::new("Name of the room", "Move it there", window, cx, move |room, window, cx| {
                    close_dialog(window, cx);
                    change(id, to(room), cx);
                })
            };
            ask_name("Another room", make, window, cx);
        }
    };
    open_menu(place, options, pick, window, cx);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::tests::device;

    #[test]
    fn steps_are_exact_and_stay_within_limits() {
        let of = |target: f64, turns: f64| {
            let details = json!({ "step": 0.1, "least": 5, "most": 21 });
            step(&device(json!({ "kind": "climate", "target": target, "details": details })), turns).to
        };
        assert_eq!((of(20.6, 1.), of(20.7, -2.), of(21., 1.)), (json!(20.7), json!(20.5), json!(21.)));
    }

    #[test]
    fn as_many_tiles_as_fit() {
        assert_eq!((columns(100.), columns(340.), columns(860.)), (1, 2, 5));
    }
}
