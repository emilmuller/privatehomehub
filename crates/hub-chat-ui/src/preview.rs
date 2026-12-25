//! The page that the AI makes, live beside the conversation. It is the very one that the AI looks at and uses, so people
//! see what it tries, and can try things themselves.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::base::motion::transition;
use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, EventEmitter, FocusHandle, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton,
    ObjectFit, Pixels, Point, RenderImage, ScrollDelta, SharedString, Size as Area, Task, Window, canvas, div, img, px,
};
use hub_app::online;
use hub_client::protocol::ai::page::Device;
use hub_local::{Held, Press, Sight, Size, View, size};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Icon, StyledText, high};
use image::Frame;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    hands::Hands,
    motion::{quick, smooth},
};

/// A page is laid out anew once its pane keeps its size for so long, and not at every step while it glides.
const SETTLED: Duration = Duration::from_millis(120);
/// How long people see where the AI has pressed.
const POINTS: Duration = Duration::from_millis(1400);
const HEAD: Pixels = px(48.);

/// The person does not want to see it any more.
pub struct Closed;

impl EventEmitter<Closed> for Preview {}

pub struct Preview {
    pub conversation: Uuid,
    folder: PathBuf,
    view: Option<View>,
    /// The latest picture of the page.
    image: Option<Arc<RenderImage>>,
    address: SharedString,
    title: SharedString,
    is_phone: bool,
    /// The size of the pane that the page was given last. Any other one is what the AI wants to see.
    given: Option<Size>,
    /// The AI looks at it as on a computer, so it is shown whole, however small that is.
    is_screen: bool,
    /// Where the AI has pressed, in pixels of the page.
    pointer: Option<((f32, f32), Instant)>,
    /// Where the page is in the window, since it was drawn the last time.
    place: Rc<Cell<Bounds<Pixels>>>,
    /// The room for it that the page knows of.
    room: Area<Pixels>,
    trouble: Option<SharedString>,
    focus: FocusHandle,
    fits: Option<Task<()>>,
    _watches: Option<Task<()>>,
}

impl Preview {
    /// Shows `open`, or without it what the AI has opened.
    pub fn new(
        conversation: Uuid,
        folder: &Path,
        open: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Hands::of_the_ai(cx).read(cx).works.pages().sharp(window.scale_factor());
        let mut this = Self {
            conversation,
            folder: folder.to_owned(),
            view: None,
            image: None,
            address: SharedString::default(),
            title: SharedString::default(),
            is_phone: false,
            given: None,
            is_screen: false,
            pointer: None,
            place: Rc::default(),
            room: Area::default(),
            trouble: None,
            focus: cx.focus_handle(),
            fits: None,
            _watches: None,
        };
        this.watch(open, cx);
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
            // From now on only the AI looks at it, and it should not see a narrow page because of this pane.
            if let Some(view) = this.view.take().filter(|_| !this.is_phone) {
                view.set_size(Size::default());
            }
        })
        .detach();
        this
    }

    pub fn open(&mut self, address: String, cx: &mut Context<Self>) {
        self.watch(Some(address), cx);
    }

    /// The AI has opened a page after this one was closed.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        if self.view.is_none() {
            self.watch(None, cx);
        }
    }

    fn watch(&mut self, open: Option<String>, cx: &mut Context<Self>) {
        let works = Hands::of_the_ai(cx).read(cx).works.clone();
        let (conversation, folder) = (self.conversation, self.folder.clone());
        self.trouble = None;
        let found = online(cx, async move {
            match open {
                Some(open) => works.pages().show(conversation, &folder, &open).await,
                None => works.pages().view(conversation).ok_or_else(|| "No page is open.".into()),
            }
        });
        self._watches = Some(cx.spawn(async move |this, cx| {
            let view = match found.await {
                Ok(view) => view,
                Err(trouble) => return drop(this.update(cx, |this, cx| this.fail(trouble, cx))),
            };
            let mut sights = view.sights();
            let begun = this.update(cx, |this, cx| {
                this.is_phone = view.size().is_phone;
                this.view = Some(view.clone());
                this.fit(cx);
                let film = view.clone();
                online(cx, async move { film.film().await })
            });
            // It films until nobody looks at it any more.
            let Ok(_film) = begun else { return };
            loop {
                let mut sight = match sights.recv().await {
                    Ok(sight) => sight,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                };
                // Only the newest picture counts.
                while matches!(sight, Sight::Frame(_)) {
                    let Ok(next) = sights.try_recv() else { break };
                    if !matches!(next, Sight::Frame(_)) {
                        let told = this.update(cx, |this, cx| this.hear(next, cx));
                        if told.is_err() {
                            return;
                        }
                        continue;
                    }
                    sight = next;
                }
                let told = match sight {
                    Sight::Frame(picture) => {
                        let image = cx.background_executor().spawn(async move { for_screen(&picture, None) }).await;
                        let Some(image) = image else { continue };
                        this.update(cx, |this, cx| this.show(image, cx))
                    }
                    Sight::Gone => {
                        return drop(this.update(cx, |this, cx| this.fail("The page was closed.".into(), cx)));
                    }
                    other => this.update(cx, |this, cx| this.hear(other, cx)),
                };
                if told.is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    fn show(&mut self, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        if let Some(old) = self.image.replace(image) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn hear(&mut self, sight: Sight, cx: &mut Context<Self>) {
        match sight {
            Sight::Page { address, title } => {
                (self.address, self.title) = (address.into(), title.into());
            }
            Sight::Pointer(at) => {
                let now = Instant::now();
                self.pointer = Some((at, now));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(POINTS).await;
                    let _ = this.update(cx, |this, cx| {
                        this.pointer.take_if(|(_, since)| *since == now);
                        cx.notify();
                    });
                })
                .detach();
            }
            Sight::Size(size) => {
                self.is_phone = size.is_phone;
                self.is_screen = !size.is_phone && self.given.is_some_and(|given| given != size);
            }
            Sight::Frame(_) | Sight::Gone => {}
        }
        cx.notify();
    }

    fn fail(&mut self, trouble: String, cx: &mut Context<Self>) {
        self.view = None;
        self.trouble = Some(trouble.into());
        cx.notify();
    }

    /// Lets the page have the size of its pane.
    fn fit(&mut self, cx: &mut Context<Self>) {
        let room = self.room;
        if self.is_phone || self.is_screen || room.width < px(80.) || room.height < px(80.) {
            return;
        }
        let Some(view) = self.view.clone() else { return };
        self.fits = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let size = Size { width: room.width.as_f32() as u32, height: room.height.as_f32() as u32, is_phone: false };
            let _ = this.update(cx, |this, _| this.given = Some(size));
            view.set_size(size);
        }));
    }

    /// The AI is done, so the page is there for the person again.
    pub fn is_theirs(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.is_screen) {
            self.fit(cx);
        }
    }

    fn set_phone(&mut self, is_phone: bool, cx: &mut Context<Self>) {
        (self.is_phone, self.is_screen) = (is_phone, false);
        match (&self.view, is_phone) {
            (Some(view), true) => view.set_size(size(Device::Phone)),
            _ => self.fit(cx),
        }
        cx.notify();
    }

    /// What this is to the page, or nothing outside of it.
    fn at(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let place = self.place.get();
        let page = self.view.as_ref()?.size();
        if !place.contains(&position) || place.size.width <= px(0.) {
            return None;
        }
        let scale = page.width as f32 / place.size.width.as_f32();
        let there = position - place.origin;
        Some((there.x.as_f32() * scale, there.y.as_f32() * scale))
    }

    fn key(&mut self, key: &str, text: Option<&str>, modifiers: Modifiers, press: Press, cx: &mut Context<Self>) {
        let Some(view) = &self.view else { return };
        let is_shortcut = modifiers.secondary(cx);
        if is_shortcut && key == "v" {
            if press == Press::Down
                && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            {
                view.write(&text);
            }
            return;
        }
        let held = Held {
            alt: modifiers.alt,
            control: modifiers.control,
            command: modifiers.platform,
            shift: modifiers.shift,
        };
        let text = text.filter(|_| !is_shortcut);
        let (key, text) = match key {
            "enter" => ("Enter", Some("\r")),
            "space" => (" ", Some(" ")),
            "tab" => ("Tab", None),
            "escape" => ("Escape", None),
            "backspace" => ("Backspace", None),
            "delete" => ("Delete", None),
            "left" => ("ArrowLeft", None),
            "right" => ("ArrowRight", None),
            "up" => ("ArrowUp", None),
            "down" => ("ArrowDown", None),
            "home" => ("Home", None),
            "end" => ("End", None),
            "pageup" => ("PageUp", None),
            "pagedown" => ("PageDown", None),
            key => (text.unwrap_or(key), text),
        };
        view.key(key, text, held, press);
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let works = Hands::of_the_ai(cx).read(cx).works.clone();
        let name = SharedString::from(works.pages().name(&self.address));
        let address = self.address.clone();
        let is_phone = self.is_phone;
        let has_page = self.view.is_some();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(HEAD)
            .pl(px(8.))
            .pr(px(8.))
            .child(Button::icon_only("again", Icon::Refresh, "Reload").on_click(cx.listener(|this, _, _, cx| {
                match &this.view {
                    Some(view) => view.reload(),
                    None if this.address.is_empty() => this.watch(None, cx),
                    None => this.watch(Some(this.address.to_string()), cx),
                }
            })))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .h(high(30.))
                    .px(px(12.))
                    .rounded_full()
                    .bg(c.subtle_hover)
                    .child(
                        div().flex_none().max_w_full().truncate().text_caption(&style).text_color(c.text).child(name),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_caption(&style)
                            .text_color(c.text_tertiary)
                            .child(self.title.clone()),
                    ),
            )
            .child(
                Button::icon_only("phone", Icon::Phone, if is_phone { "Desktop size" } else { "Phone size" })
                    .selected(is_phone)
                    .disabled(!has_page)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_phone(!is_phone, cx))),
            )
            .child(
                Button::icon_only("elsewhere", Icon::Apart, "Open in browser")
                    .disabled(self.address.is_empty())
                    .on_click(move |_, _, cx| cx.open_url(&address)),
            )
            .child(
                Button::icon_only("close", Icon::Close, "Close").on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
            )
    }

    /// The page itself, where people use it.
    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Some(image) = self.image.clone() else {
            let waits = div().size_full().flex().items_center().justify_center();
            return waits
                .child(AssistantIcon::new("comes", px(22.)).working(self.trouble.is_none()))
                .into_any_element();
        };
        let page = self.view.as_ref().map_or_else(Size::default, View::size);
        let place = self.place.clone();
        let measure = canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {}).absolute().inset_0();
        let shown = self.place.get().size.width.as_f32().max(1.);
        let pointer = self.pointer.map(|((x, y), since)| {
            let scale = shown / page.width as f32;
            let x = transition("pointer-x", x * scale, smooth(), window, cx);
            let y = transition("pointer-y", y * scale, smooth(), window, cx);
            let is_leaving = since.elapsed() > POINTS.mul_f32(0.8);
            let strength = transition("pointer", if is_leaving { 0. } else { 1.0_f32 }, quick(), window, cx);
            div()
                .absolute()
                .left(px(x - 11.))
                .top(px(y - 11.))
                .opacity(strength)
                .child(AssistantIcon::new("points", px(22.)).working(true))
        });
        // A picture that is a pixel off would be scaled, which makes every letter soft.
        let drawn = image.size(0).map(|pixels| pixels.0 as f32 / window.scale_factor());
        let room = self.place.get().size;
        let is_off = |drawn: f32, room: Pixels| (drawn - room.as_f32()).abs() < 2.;
        let picture = match is_off(drawn.width, room.width) && is_off(drawn.height, room.height) {
            true => img(image).w(px(drawn.width)).h(px(drawn.height)),
            false => img(image).size_full().object_fit(ObjectFit::Cover),
        };
        let screen = div()
            .id("page")
            .relative()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|this, event: &gpui_kit::MouseMoveEvent, _, _| {
                if let (Some(at), Some(view)) = (this.at(event.position), &this.view) {
                    view.point(at, event.pressed_button == Some(MouseButton::Left));
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if let (Some(at), Some(view)) = (this.at(event.position), &this.view) {
                        view.press(Press::Down, at, event.click_count);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseUpEvent, _, _| {
                    if let (Some(at), Some(view)) = (this.at(event.position), &this.view) {
                        view.press(Press::Up, at, event.click_count);
                    }
                }),
            )
            .on_scroll(cx.listener(|this, event: &gpui_kit::ScrollEvent, _, cx| {
                let by = match event.delta {
                    ScrollDelta::Pixels(by) => (by.x.as_f32(), by.y.as_f32()),
                    ScrollDelta::Lines(by) => (by.x * 40., by.y * 40.),
                    ScrollDelta::Pages(by) => (by.x * 600., by.y * 600.),
                };
                if let (Some(at), Some(view)) = (this.at(event.position), &this.view) {
                    view.scroll(at, by);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let stroke = &event.keystroke;
                this.key(&stroke.key, stroke.key_char.as_deref(), stroke.modifiers, Press::Down, cx);
                cx.stop_propagation();
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                let stroke = &event.keystroke;
                this.key(&stroke.key, stroke.key_char.as_deref(), stroke.modifiers, Press::Up, cx);
            }))
            .child(picture)
            .child(measure)
            .children(pointer);
        let around = || div().size_full().flex().items_center().justify_center().bg(c.subtle_hover);
        // As large as it is in reality, or smaller when there is no room for that.
        let (width, height) = (page.width as f32, page.height as f32);
        let scale = |edge: f32| {
            let room = (self.room.width.as_f32() - edge, self.room.height.as_f32() - edge);
            (room.0 / width).min(room.1 / height).clamp(0.1, 1.)
        };
        if page.is_phone {
            let scale = scale(48.);
            let phone = screen.w(px(width * scale)).h(px(height * scale)).rounded(px(34. * scale));
            let phone =
                div().p(px(9. * scale)).rounded(px(43. * scale)).bg(gpui_kit::rgb(0x16161a)).shadow_lg().child(phone);
            around().child(phone).into_any_element()
        } else if self.is_screen {
            let scale = scale(32.);
            let screen = screen.w(px(width * scale)).h(px(height * scale)).rounded(px(6.)).shadow_lg();
            around().child(screen).into_any_element()
        } else {
            screen.size_full().into_any_element()
        }
    }
}

/// In the order of the bytes that the screen wants, and not much wider than it is shown, because the screen leaves out
/// rows of pixels when it makes something a lot smaller, and nobody can read what is left.
pub fn for_screen(picture: &[u8], wide: Option<Pixels>) -> Option<Arc<RenderImage>> {
    let mut pixels = image::load_from_memory(picture).ok()?.into_rgba8();
    let wide = wide.map(f32::from).filter(|wide| *wide >= 1. && *wide * 1.3 < pixels.width() as f32);
    if let Some(wide) = wide {
        let high = wide * pixels.height() as f32 / pixels.width() as f32;
        pixels = image::imageops::thumbnail(&pixels, wide.round() as u32, high.round().max(1.) as u32);
    }
    pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let this = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.room != bounds.size {
                        this.room = bounds.size;
                        this.fit(cx);
                        cx.notify();
                    }
                });
            },
            |_, (), _, _| {},
        );
        let trouble = self.trouble.clone().map(|trouble| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(32.))
                .bg(c.window.opacity(0.92))
                .child(
                    div().max_w(px(340.)).text_center().text_body(&style).text_color(c.text_secondary).child(trouble),
                )
        });
        let page = self.page(window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .occlude()
            .bg(c.window)
            .border_l_1()
            .border_color(c.divider)
            .child(self.head(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(c.divider)
                    .child(measure.absolute().inset_0())
                    .child(page)
                    .children(trouble),
            )
    }
}
