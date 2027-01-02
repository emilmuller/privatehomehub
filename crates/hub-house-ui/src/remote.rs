//! The remote control of a TV: on the computer with the mouse or the keyboard, and on a phone with a finger.

use std::{cell::Cell, collections::VecDeque, f32::consts::FRAC_PI_4, rc::Rc, time::Duration};

use gpui_kit::component::{
    input::{InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton, PathBuilder,
    Pixels, Point, Role, SharedString, Window, canvas, div, point, px, rgb,
};
use hub_app::{Account, failure, online_aside};
use hub_client::protocol::house::{CODE, Command, Device, PAIR, TYPE};
use hub_colors::Hue;
use hub_ui::{ActiveStyle, Button, Field, FormGroup, Icon, KeyboardFocus, Kind, Notice, Style, StyledText, Tone, smooth};
use hub_views::house::remote::{Held, RemoteButton, by_key, has_remote, on_ring};
use uuid::Uuid;

use crate::state::{House, act};

/// The ring with the arrows, and the button in its middle.
const RING: f32 = 196.;
const MIDDLE: f32 = 78.;
/// Large enough for a finger.
const KEY: f32 = 48.;
const ROCKER: f32 = 54.;
/// How wide the ring is together with the buttons beside it.
const ROW: f32 = RING + 2. * (ROCKER + 16.);
/// From then on, a button that is held down repeats itself or means something else.
const HELD_AFTER: Duration = Duration::from_millis(450);
const REPEATS_EVERY: Duration = Duration::from_millis(130);
const COMPLAINS: Duration = Duration::from_secs(7);

pub struct Remote {
    id: Uuid,
    /// What the TV wasn't told yet. It gets one after the other, or digits would come in the wrong order.
    waits: VecDeque<Command>,
    is_sending: bool,
    /// The button that somebody holds down.
    down: Option<&'static str>,
    /// Counts how often that was another one.
    turn: u64,
    /// It has done already what it does while it's held down.
    has_held: bool,
    shows_numbers: bool,
    text: Entity<InputState>,
    /// There is a field on the screen of the TV, and what somebody types goes there.
    types: bool,
    focus: FocusHandle,
    trouble: Option<SharedString>,
}

impl Remote {
    pub fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe(&text, |this, text, event, cx| match event {
            InputEvent::Change => {
                let text = text.read(cx).value().to_string();
                // The TV gets all of it each time, so nobody needs what it was a letter ago.
                this.waits.retain(|waits| waits.name != TYPE);
                this.send(Command::to(TYPE, text), cx);
            }
            InputEvent::PressEnter { .. } => this.press("ok", cx),
            _ => {}
        })
        .detach();
        let house = House::of(cx);
        cx.observe_in(&house, window, |this, _, window, cx| this.follow(window, cx)).detach();
        let focus = cx.focus_handle().tab_stop(true).tab_index(0);
        // Whoever opens it on a computer can use the arrow keys right away.
        focus.focus(window, cx);
        Self {
            id,
            waits: VecDeque::new(),
            is_sending: false,
            down: None,
            turn: 0,
            has_held: false,
            shows_numbers: false,
            text,
            types: false,
            focus,
            trouble: None,
        }
    }

    /// As soon as the TV has a field, somebody can type without a click, and use the arrow keys again after it.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let types = House::of(cx).read(cx).device(self.id).is_some_and(|device| device.can(TYPE));
        if std::mem::replace(&mut self.types, types) == types {
            return;
        }
        let in_field = self.text.focus_handle(cx).is_focused(window);
        if types {
            self.text.update(cx, |text, cx| text.set_value("", window, cx));
            if self.focus.is_focused(window) {
                self.text.update(cx, |text, cx| text.focus(window, cx));
            }
        } else if in_field {
            self.focus.focus(window, cx);
        }
    }

    /// A line of text has no use for these, but the list of what the TV has found below it does.
    fn on_key_in_field(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let name = match event.keystroke.key.as_str() {
            "up" => "up",
            "down" => "down",
            _ => return,
        };
        cx.stop_propagation();
        self.press(name, cx);
    }

    fn button(&self, name: &str, cx: &mut App) -> Option<RemoteButton> {
        RemoteButton::of(&House::of(cx).read(cx).device(self.id)?, name)
    }

    fn press(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(button) = self.button(name, cx) {
            self.send(button.press(), cx);
        }
    }

    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        self.waits.push_back(command);
        if !std::mem::replace(&mut self.is_sending, true) {
            self.send_next(cx);
        }
    }

    fn send_next(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self.waits.pop_front() else {
            self.is_sending = false;
            return;
        };
        let (session, id) = (Account::session(cx), self.id);
        let sent = online_aside(cx, async move { session.use_device(id, &command, false).await });
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            let has_failed = sent.is_err();
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.trouble = None,
                    Err(error) => {
                        this.waits.clear();
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                this.send_next(cx);
                cx.notify();
            });
            if has_failed {
                cx.background_executor().timer(COMPLAINS).await;
                let _ = this.update(cx, |this, cx| {
                    this.trouble = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Somebody holds a button down.
    fn begin(&mut self, name: &'static str, cx: &mut Context<Self>) {
        let Some(button) = self.button(name, cx) else { return };
        (self.down, self.has_held) = (Some(name), false);
        self.turn += 1;
        let turn = self.turn;
        // One that can mean something else waits for that.
        if button.held != Held::MeansMore {
            self.send(button.press(), cx);
        }
        cx.notify();
        if button.held == Held::Nothing {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HELD_AFTER).await;
            loop {
                let goes_on = this.update(cx, |this, cx| {
                    if this.down != Some(name) || this.turn != turn {
                        return false;
                    }
                    let is_first = !std::mem::replace(&mut this.has_held, true);
                    match button.held {
                        Held::MeansMore if is_first => this.send(button.hold(), cx),
                        // A slow TV doesn't go on after somebody has let go.
                        Held::Repeats if this.waits.is_empty() && !this.is_sending => this.send(button.press(), cx),
                        _ => {}
                    }
                    button.held == Held::Repeats
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(REPEATS_EVERY).await;
            }
        })
        .detach();
    }

    fn end(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.down.take() else { return };
        if let Some(button) = self.button(name, cx)
            && button.held == Held::MeansMore
            && !self.has_held
        {
            self.send(button.press(), cx);
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let has_others = keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform;
        // Keys belong to the field while somebody types in it, and to a button that Tab has led to.
        if has_others || !self.focus.is_focused(window) {
            return;
        }
        let Some(name) = by_key(&keys.key, keys.key_char.as_deref()) else { return };
        cx.stop_propagation();
        // Held down, a key repeats by itself, and often faster than a TV.
        if !event.is_held || (self.waits.is_empty() && !self.is_sending) {
            self.press(name, cx);
        }
    }

    /// What all buttons have: they light up while somebody presses them.
    fn key(&self, button: RemoteButton, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Stateful<Div> {
        let (style, name) = (cx.style(), button.name);
        let c = &style.colors;
        let id = gpui_kit::ElementId::from(SharedString::from(format!("remote {name}")));
        let focus = KeyboardFocus::of(&id, window, cx);
        let is_down = self.down == Some(name);
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(button.label)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_color(c.text)
            .map(|this| match is_down {
                true => this.bg(c.control_pressed),
                false => this.bg(c.control).hover(|this| this.bg(c.control_hover)),
            })
            .map(|this| match button.icon {
                Some(icon) => this.child(Icon::Named(icon).size(px(20.))),
                None => this.text_strong(&style).child(button.label),
            })
            .track_focus(&focus.handle)
            .children(focus.ring(px(KEY / 2.), &style))
            .tooltip(move |window, cx| Tooltip::new(button.with_key()).build(window, cx))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.touch(name, window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end(cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.press(name, cx);
                }
            }))
    }

    /// A finger or the mouse goes down on a button. The keyboard goes on to work as well.
    fn touch(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.focus.focus(window, cx);
        self.begin(name, cx);
    }

    /// Two buttons for more and less, in one piece with what they are about between them.
    fn rocker(
        &self,
        [more, middle, less]: [&'static str; 3],
        device: &Device,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let c = cx.style().colors.clone();
        let of = |name| RemoteButton::of(device, name);
        let (more, less) = (of(more)?, of(less)?);
        let part = |button, this: &Self, window: &mut Window, cx: &mut Context<Self>| {
            this.key(button, window, cx).w(px(ROCKER)).h(px(62.))
        };
        let (more, less) = (part(more, self, window, cx), part(less, self, window, cx));
        let middle = of(middle).map(|button| self.key(button, window, cx).size(px(44.)));
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .justify_between()
                .w(px(ROCKER))
                .h(px(RING))
                .rounded(px(ROCKER / 2.))
                .bg(c.control)
                .child(more)
                .children(middle)
                .child(less),
        )
    }

    /// The four arrows around OK.
    fn ring(&self, device: &Device, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let arrows = ["up", "right", "down", "left"].map(|name| RemoteButton::of(device, name));
        let [Some(up), Some(right), Some(down), Some(left)] = arrows else { return None };
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (measured, touched) = (place.clone(), place);
        let (side, lit) = (self.down, c.control_pressed);
        let light = canvas(
            move |bounds, _, _| measured.set(bounds),
            move |bounds, (), window, _| {
                let turned = match side {
                    Some("up") => 3.,
                    Some("right") => 0.,
                    Some("down") => 1.,
                    Some("left") => 2.,
                    _ => return,
                };
                quarter(bounds.center(), turned, lit, window);
            },
        );
        let sign = |button: RemoteButton| {
            let icon = button.icon.map(|icon| Icon::Named(icon).size(px(24.)).text_color(c.text));
            div().absolute().flex().items_center().justify_center().size(px(KEY)).children(icon)
        };
        let middle = px((RING - KEY) / 2.);
        let edge = px(5.);
        let ok = div()
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .left(px((RING - MIDDLE) / 2.))
            .top(px((RING - MIDDLE) / 2.))
            .size(px(MIDDLE))
            .rounded_full()
            .bg(if self.down == Some("ok") { c.accent_pressed } else { c.accent_ground })
            .text_color(c.on_accent)
            .text_strong(&style)
            .child("OK");
        let ring = div()
            .id("remote ring")
            .relative()
            .flex_none()
            .size(px(RING))
            .rounded_full()
            .bg(c.control)
            .child(light.absolute().inset_0())
            .child(sign(up).left(middle).top(edge))
            .child(sign(right).top(middle).right(edge))
            .child(sign(down).left(middle).bottom(edge))
            .child(sign(left).top(middle).left(edge))
            .child(ok)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    let away = event.position - touched.get().center();
                    if let Some(name) = on_ring(away.x.as_f32(), away.y.as_f32(), MIDDLE / 2., RING / 2.) {
                        this.touch(name, window, cx);
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end(cx)));
        Some(ring.into_any_element())
    }

    fn row(
        &self,
        names: &[&'static str],
        device: &Device,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let known: Vec<_> = names.iter().filter_map(|name| RemoteButton::of(device, name)).collect();
        let keys: Vec<_> = known.into_iter().map(|button| self.key(button, window, cx).size(px(KEY))).collect();
        (!keys.is_empty()).then(|| div().flex().justify_center().gap(px(14.)).children(keys))
    }

    /// What somebody needs less often: the digits, the colors and what belongs to watching TV.
    fn numbers(&self, device: &Device, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ROWS: [[&str; 3]; 4] =
            [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"], ["channels", "0", "guide"]];
        let rows: Vec<_> = ROWS.iter().filter_map(|row| self.row(row, device, window, cx)).collect();
        let colors = [("red", Hue::Red), ("green", Hue::Green), ("yellow", Hue::Yellow), ("blue", Hue::Blue)];
        let colors = colors.into_iter().filter_map(|(name, hue)| Some((RemoteButton::of(device, name)?, hue)));
        let colors: Vec<_> = colors
            .map(|(button, hue)| {
                let button = RemoteButton { icon: None, label: button.label, ..button };
                let color: Hsla = rgb(hue.fill(false)).into();
                let key = self.key(button, window, cx).w(px(56.)).h(px(26.));
                // Its color says which one it is.
                key.bg(color).text_color(gpui_kit::transparent_black())
            })
            .collect();
        let others = self.row(&["info", "exit", "stop", "source"], device, window, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(rows)
            .child(div().flex().justify_center().gap(px(10.)).children(colors))
            .children(others)
    }
}

/// A quarter of the ring. The first one is on the right, and they go on clockwise.
fn quarter(center: Point<Pixels>, turned: f32, color: Hsla, window: &mut Window) {
    const STEPS: usize = 24;
    let at = |radius: f32, share: f32| {
        let (y, x) = (FRAC_PI_4 * (2. * turned - 1. + 2. * share)).sin_cos();
        center + point(px(radius * x), px(radius * y))
    };
    let mut path = PathBuilder::fill();
    path.move_to(at(RING / 2., 0.));
    for step in 1..=STEPS {
        path.line_to(at(RING / 2., step as f32 / STEPS as f32));
    }
    for step in (0..=STEPS).rev() {
        path.line_to(at(MIDDLE / 2., step as f32 / STEPS as f32));
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Says what somebody has to do in front of a TV that doesn't let this home control it yet.
pub fn permission(device: &Device, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let details = &device.details;
    if !details.needs_permission || !device.reachable {
        return None;
    }
    if details.needs_code {
        return Some(code(device, window, cx));
    }
    let style = &cx.style();
    let of = device.clone();
    let again = Button::new("ask-again", "Ask again")
        .on_click(move |_, window, cx| act(&of, Command::new(PAIR), window, cx));
    let words = "The TV asks on its screen whether your hub can connect. Allow it with its remote, or with the button on \
                 the TV itself.";
    let hint = "No question on the TV? Turn it on first, then ask again.";
    let hint = div().text_caption(style).child(hint);
    let notice = Notice::new(Tone::Info, "Allow access on the TV").text(words);
    Some(notice.child(div().flex().flex_col().gap(px(8.)).pt(px(6.)).child(hint).child(div().flex().child(again))).into_any_element())
}

/// The same for one that shows a code, which somebody has to enter here.
fn code(device: &Device, window: &mut Window, cx: &mut App) -> AnyElement {
    let (shows, of) = (device.details.shows_code, device.clone());
    let key = SharedString::from(format!("{} code", device.id));
    let entry = window.use_keyed_state(key, cx, |window, cx| CodeEntry::new(of.clone(), window, cx));
    let field = entry.read(cx).field.clone();
    let show = Button::new("show-code", if shows { "Show a new code" } else { "Show code" }).on_click({
        let field = field.clone();
        move |_, window, cx| {
            field.update(cx, |field, cx| field.set_value("", window, cx));
            act(&of, Command::new(PAIR), window, cx);
        }
    });
    if !shows {
        let words = "To use the remote control here, your hub needs a code that the TV shows on its screen.";
        let notice = Notice::new(Tone::Info, "Allow access on the TV").text(words);
        return notice.child(div().flex().pt(px(8.)).child(show)).into_any_element();
    }
    let connect = Button::new("connect", "Connect")
        .primary()
        .on_click(move |_, window, cx| entry.update(cx, |entry, cx| entry.connect(window, cx)));
    let field = Field::new(&field, "Code").hint("Six characters, each a digit or a letter from A to F");
    let buttons = div().flex().flex_wrap().gap(px(8.)).child(connect).child(show);
    let form = div().flex().flex_col().gap(px(12.)).pt(px(8.)).child(field).child(buttons);
    Notice::new(Tone::Info, "Enter the code that the TV shows").child(form).into_any_element()
}

struct CodeEntry {
    device: Device,
    field: Entity<InputState>,
}

impl CodeEntry {
    fn new(device: Device, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.connect(window, cx);
            }
        })
        .detach();
        Self { device, field }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.field.read(cx).value().trim().to_owned();
        if !code.is_empty() {
            act(&self.device, Command::to(CODE, code), window, cx);
        }
    }
}

/// The apps on it, to open one of them.
pub fn apps(device: &Device, style: &Style) -> Option<AnyElement> {
    if !device.can("app") || device.details.apps.is_empty() {
        return None;
    }
    let now = device.details.app.as_ref();
    let one = |app: &String| {
        let (of, to) = (device.clone(), app.clone());
        let button = Button::new(SharedString::from(format!("app {app}")), app.clone())
            .on_click(move |_, window, cx| act(&of, Command::to("app", to.clone()), window, cx));
        if now == Some(app) { button.primary() } else { button }
    };
    let apps = div().flex().flex_wrap().gap(px(6.)).children(device.details.apps.iter().map(one));
    let title = div().text_strong(style).child("Apps");
    Some(div().flex().flex_col().gap(px(8.)).child(title).child(apps).into_any_element())
}

/// Turns the sound off and on, beside how loud it is.
pub fn mute(device: &Device) -> Option<Button> {
    let is_muted = device.details.is_muted.filter(|_| device.can("mute"))?;
    let of = device.clone();
    let (icon, words) = if is_muted { ("mute", "Unmute") } else { ("volume", "Mute") };
    let button = Button::icon_only("mute", Icon::Named(icon), words).kind(Kind::Subtle);
    Some(button.on_click(move |_, window, cx| act(&of, Command::to("mute", !is_muted), window, cx)))
}

/// A phone only shows one while somebody types.
fn has_keyboard(window: &Window) -> bool {
    let is_phone = cfg!(target_family = "wasm") && window.viewport_size().width < px(600.);
    !is_phone && !cfg!(any(target_os = "ios", target_os = "android"))
}

impl Render for Remote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(device) = House::of(cx).read(cx).device(self.id).filter(has_remote) else {
            return div().into_any_element();
        };
        let style = cx.style();
        let main = match self.shows_numbers {
            true => self.numbers(&device, window, cx).into_any_element(),
            false => {
                let volume = self.rocker(["volume_up", "mute", "volume_down"], &device, window, cx);
                let channel = self.rocker(["channel_up", "channels", "channel_down"], &device, window, cx);
                let ring = self.ring(&device, cx);
                // On a narrow phone they come closer together.
                let line = div().flex().justify_between().gap(px(6.)).w_full().max_w(px(ROW)).mx_auto();
                line.children(volume).children(ring).children(channel).into_any_element()
            }
        };
        let below = self.row(&["back", "home", "settings"], &device, window, cx);
        let plays = self.row(&["rewind", "play", "pause", "forward"], &device, window, cx);
        let (icon, words) = match self.shows_numbers {
            true => ("adjust", "Show arrow buttons"),
            false => ("hash", "Show number buttons"),
        };
        let numbers = Button::icon_only("numbers", Icon::Named(icon), words).large().kind(Kind::Subtle).on_click(
            cx.listener(|this, _, _, cx| {
                this.shows_numbers = !this.shows_numbers;
                cx.notify();
            }),
        );
        let below = below.map(|below| below.items_center().child(numbers));
        let types = device.can(TYPE).then(|| {
            let hint = "Appears on the TV while you type.";
            let field = FormGroup::new().child(Field::new(&self.text, "Text").hint(hint));
            div().capture_key_down(cx.listener(Self::on_key_in_field)).child(field)
        });
        let keys = has_keyboard(window).then(|| {
            let words = "You can also use the arrow keys, Enter for OK and Backspace for Back. Point at a button to see its \
                         key.";
            div().text_caption(&style).text_center().child(words)
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words));
        div()
            .id("remote")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .gap(px(18.))
            .text_body(&style)
            .child(main)
            .children(below)
            .children(plays)
            .child(smooth("remote trouble").in_gap(px(18.)).children(trouble))
            .children(types)
            .children(keys)
            .into_any_element()
    }
}
