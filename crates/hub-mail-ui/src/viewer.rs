//! The photos and letters of a mail, as large as the window, without another program.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollEvent, ScrollHandle, SharedString, Size, Window, WindowControlArea, black,
    div, img, point, px, size, white,
};
use hub_app::words::size as size_of;
use hub_client::protocol::mail::MailFile;
use hub_ui::{
    ActiveStyle, Button, FileIcon, Icon, Notice, Scrolls, StyledText, Tone, WindowMenuArea, motion::Opener,
    over_window, progress_ring_on,
};
use uuid::Uuid;

use crate::looks::{Looks, Sheet};

/// The bar above it.
const BAR: f32 = 52.;
/// Around what somebody looks at.
const EDGE: f32 = 24.;
/// Lines on paper are easy to read at this width.
const PAPER: f32 = 860.;
const LARGEST: f32 = 8.;
const STEP: f32 = 1.4;
/// How far a key moves the pages, and how far one turn of the wheel does.
const LINE: f32 = 60.;

pub enum Did {
    Closed,
    /// Somebody wants to have it among their files in the hub.
    Keep(MailFile),
    Download(MailFile),
    /// In the program that this computer has for it.
    Open(MailFile),
}

impl EventEmitter<Did> for Viewer {}

pub struct Viewer {
    mail: Uuid,
    files: Vec<MailFile>,
    index: usize,
    looks: Entity<Looks>,
    /// 1 fits into the window.
    zoom: f32,
    /// How far a photo was moved from the middle.
    at: Point<Pixels>,
    held: Option<Point<Pixels>>,
    /// The pages of a letter.
    scroll: ScrollHandle,
    /// The file is on its way to where somebody wants it.
    is_busy: bool,
    said: Option<(Tone, SharedString)>,
    focus: FocusHandle,
    /// Where somebody was before.
    before: Option<FocusHandle>,
    opener: Opener,
}

impl Viewer {
    /// `index` is the place of the first one to see among `files`, and all of them have a look.
    pub fn new(mail: Uuid, files: Vec<MailFile>, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let looks = Looks::of(cx);
        cx.observe(&looks, |_, _, cx| cx.notify()).detach();
        let (focus, before) = (cx.focus_handle(), window.focused(cx));
        focus.focus(window, cx);
        Self {
            mail,
            files,
            index,
            looks,
            zoom: 1.,
            at: Point::default(),
            held: None,
            scroll: ScrollHandle::new(),
            opener: Opener::clicked(window),
            is_busy: false,
            said: None,
            focus,
            before,
        }
    }

    /// What came of something that somebody pressed here.
    pub fn say(&mut self, is_busy: bool, said: Option<(Tone, SharedString)>, cx: &mut Context<Self>) {
        if self.is_busy != is_busy || self.said != said {
            (self.is_busy, self.said) = (is_busy, said);
            cx.notify();
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.before.take() {
            before.focus(window, cx);
        }
        cx.emit(Did::Closed);
    }

    fn turn(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        let Some(to) = to.filter(|to| *to < self.files.len()) else { return };
        self.index = to;
        (self.zoom, self.at) = (1., Point::default());
        self.scroll = ScrollHandle::new();
        cx.notify();
    }

    /// Enlarges it around a point, which is measured from the middle.
    fn enlarge(&mut self, by: f32, around: Point<Pixels>, cx: &mut Context<Self>) {
        let zoom = (self.zoom * by).clamp(if self.file().is_photo() { 1. } else { 0.5 }, LARGEST);
        let by = zoom / self.zoom;
        self.zoom = zoom;
        self.at = point(around.x - (around.x - self.at.x) * by, around.y - (around.y - self.at.y) * by);
        // The same words stay in view.
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x * by, offset.y * by));
        cx.notify();
    }

    fn file(&self) -> &MailFile {
        &self.files[self.index]
    }

    fn sheet(&self, page: u32, is_large: bool) -> Sheet {
        Sheet { mail: self.mail, file: self.file().index, page, is_large }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let window_high = self.scroll.bounds().size.height;
        let mut go = |by: Pixels| {
            let offset = self.scroll.offset();
            let lowest = -self.scroll.max_offset().y;
            self.scroll.set_offset(point(offset.x, (offset.y - by).clamp(lowest.min(px(0.)), px(0.))));
            cx.notify();
        };
        match event.keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "left" => self.turn(self.index.checked_sub(1), cx),
            "right" => self.turn(Some(self.index + 1), cx),
            "+" | "=" => self.enlarge(STEP, Point::default(), cx),
            "-" => self.enlarge(1. / STEP, Point::default(), cx),
            "0" => self.enlarge(1. / self.zoom, Point::default(), cx),
            "down" => go(px(LINE)),
            "up" => go(px(-LINE)),
            "pagedown" | "space" => go(window_high * 0.9),
            "pageup" => go(-window_high * 0.9),
            "home" => go(px(-1e7)),
            "end" => go(px(1e7)),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The best picture of a page that is here. The small one stands in while the large one comes.
    fn picture(&self, page: u32, cx: &mut Context<Self>) -> Option<std::sync::Arc<gpui_kit::RenderImage>> {
        let (large, small) = (self.sheet(page, true), self.sheet(page, false));
        self.looks.update(cx, |looks, cx| looks.picture(large, cx).or_else(|| looks.known(small)))
    }

    fn photo(&mut self, shape: (u32, u32), room: Size<Pixels>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (width, height) = (shape.0.max(1) as f32, shape.1.max(1) as f32);
        // A small picture does not get much larger than it is.
        let most = 1.5 / window.scale_factor();
        let (across, down) = (room.width.as_f32() - 2. * EDGE, room.height.as_f32() - 2. * EDGE);
        let fit = (across / width).min(down / height).min(most).max(0.01) * self.zoom;
        let shown = size(px(width * fit), px(height * fit));
        let free = |shown: Pixels, room: Pixels| ((shown - room) / 2. + px(EDGE)).max(px(0.));
        let (x, y) = (free(shown.width, room.width), free(shown.height, room.height));
        // Nobody can push it out of the window.
        self.at = match self.zoom > 1. {
            true => point(self.at.x.clamp(-x, x), self.at.y.clamp(-y, y)),
            false => Point::default(),
        };
        let middle = point(room.width / 2., room.height / 2.);
        let place = div()
            .absolute()
            .left(middle.x - shown.width / 2. + self.at.x)
            .top(middle.y - shown.height / 2. + self.at.y)
            .w(shown.width)
            .h(shown.height);
        let photo = match self.picture(0, cx) {
            Some(picture) => place.child(img(picture).size_full()),
            None => place.bg(white().opacity(0.06)),
        };
        let photo = photo.id("shown").on_click(|_, _, cx| cx.stop_propagation());
        div()
            .id("photo")
            .relative()
            .size_full()
            .overflow_hidden()
            .when(self.zoom > 1., |this| this.cursor_grab())
            .when(self.zoom <= 1., |this| this.on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
            .child(photo)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.held = Some(event.position);
                    if event.click_count == 2 {
                        let by = if this.zoom > 1. { 1. / this.zoom } else { 2.5 };
                        this.enlarge(by, event.position - point(px(0.), px(BAR)) - middle, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(from) = this.held.filter(|_| event.dragging()) else { return };
                this.at += event.position - from;
                this.held = Some(event.position);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| this.held = None))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let turned = event.delta.pixel_delta(px(40.)).y.as_f32();
                this.enlarge((turned / 400.).exp(), event.position - point(px(0.), px(BAR)) - middle, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn pages(&mut self, shapes: &[(u32, u32)], room: Size<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let wide = (room.width.as_f32() - 2. * EDGE).min(PAPER) * self.zoom;
        let (top, high) = (-self.scroll.offset().y.as_f32(), room.height.as_f32());
        let mut from = EDGE;
        let pages: Vec<_> = shapes
            .iter()
            .zip(0..)
            .map(|((width, height), page)| {
                let tall = wide * *height as f32 / (*width).max(1) as f32;
                // Only what somebody sees, and what comes next.
                let is_near = from < top + 2. * high && from + tall > top - high;
                from += tall + EDGE;
                let picture = is_near.then(|| self.picture(page, cx)).flatten();
                div()
                    .id(("page", page))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .flex_none()
                    .w(px(wide))
                    .h(px(tall))
                    .bg(white())
                    .rounded(px(3.))
                    .overflow_hidden()
                    .children(picture.map(|picture| img(picture).size_full()))
            })
            .collect();
        div()
            .id("pages")
            .size_full()
            .scrolls_both_ways()
            .track_scroll(&self.scroll)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if event.modifiers.secondary(cx) {
                    let turned = event.delta.pixel_delta(px(40.)).y.as_f32();
                    this.enlarge((turned / 400.).exp(), Point::default(), cx);
                    cx.stop_propagation();
                } else {
                    // Other pages come into view.
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(EDGE))
                    .min_w_full()
                    .w(px(wide + 2. * EDGE))
                    .py(px(EDGE))
                    .children(pages),
            )
            .into_any_element()
    }

    /// The page in the middle of the window, from 1.
    fn page_in_view(&self, shapes: &[(u32, u32)], room: Size<Pixels>) -> usize {
        let wide = (room.width.as_f32() - 2. * EDGE).min(PAPER) * self.zoom;
        let middle = room.height.as_f32() / 2. - self.scroll.offset().y.as_f32();
        let mut until = EDGE;
        let before = shapes.iter().take_while(|(width, height)| {
            until += wide * *height as f32 / (*width).max(1) as f32 + EDGE;
            until < middle
        });
        (before.count() + 1).min(shapes.len())
    }

    fn bar(&self, about: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let deed = |name: &'static str, icon: Icon, did: fn(MailFile) -> Did, cx: &mut Context<Self>| {
            Button::icon_only(name, icon, name)
                .on_click(cx.listener(move |this, _, _, cx| cx.emit(did(this.file().clone()))))
        };
        let step = |name: &'static str, icon: &'static str, by: f32, cx: &mut Context<Self>| {
            Button::icon_only(name, Icon::Named(icon), name)
                .on_click(cx.listener(move |this, _, _, cx| this.enlarge(by, Point::default(), cx)))
        };
        let tools = div()
            .occlude()
            .flex()
            .flex_none()
            .gap(px(2.))
            .child(step("Zoom out", "zoom-out", 1. / STEP, cx))
            .child(step("Zoom in", "zoom-in", STEP, cx))
            .child(deed("Save to your files", Icon::Folder, Did::Keep, cx))
            .child(deed("Download", Icon::Download, Did::Download, cx))
            .child(deed("Open in another app", Icon::Named("apart"), Did::Open, cx))
            .child(
                Button::icon_only("Close", Icon::Close, "Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(BAR))
            .pl(px(16.))
            .pr(px(10.))
            .window_control_area(WindowControlArea::Drag)
            .offers_window_menu()
            .child(FileIcon::of(&self.file().name).size(px(20.)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(px(10.))
                    .child(div().truncate().text_body(&style).text_color(white()).child(self.file().name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_caption(&style)
                            .text_color(white().opacity(0.68))
                            .child(about.join(", ")),
                    ),
            )
            .child(tools)
    }

    /// To the one before or after it.
    fn arrow(&self, is_next: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let to = if is_next { Some(self.index + 1) } else { self.index.checked_sub(1) };
        let to = to.filter(|to| *to < self.files.len())?;
        let (id, icon, name) = match is_next {
            true => ("next", Icon::ChevronRight, "Next"),
            false => ("before", Icon::ChevronLeft, "Previous"),
        };
        let button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .size(px(44.))
            .rounded_full()
            .bg(black().opacity(0.45))
            .hover(|this| this.bg(black().opacity(0.7)))
            .child(icon.size(px(20.)).text_color(white()))
            .on_click(cx.listener(move |this, _, _, cx| this.turn(Some(to), cx)));
        let place = div().absolute().top_0().bottom_0().flex().items_center();
        let place = if is_next { place.right(px(16.)) } else { place.left(px(16.)) };
        Some(place.child(button).into_any_element())
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        over_window("viewer-opens", self.opener, window, cx, |window, cx| self.view(window, cx))
    }
}

impl Viewer {
    fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let all = window.viewport_size();
        let room = size(all.width, all.height - px(BAR));
        let file = self.file().clone();
        let look = self.looks.update(cx, |looks, cx| looks.look(self.mail, file.index, cx).cloned());
        let mut about = vec![size_of(file.size.cast_signed())];
        let style = cx.style();
        let content = match look {
            None => {
                let ring = progress_ring_on("looking", px(28.), white());
                div().size_full().flex().items_center().justify_center().child(ring).into_any_element()
            }
            Some(look) if look.pages.is_empty() || self.looks.read(cx).has_failed(self.sheet(0, true)) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.))
                .child(FileIcon::of(&file.name).size(px(56.)))
                .child(
                    div()
                        .text_body(&style)
                        .text_color(white().opacity(0.8))
                        .child("There is no preview. The file may be damaged or password-protected."),
                )
                .into_any_element(),
            Some(look) if file.is_photo() => self.photo(look.pages[0], room, window, cx),
            Some(look) => {
                let count = look.pages.len();
                if count > 1 {
                    about.insert(0, format!("Page {} of {count}", self.page_in_view(&look.pages, room)));
                }
                self.pages(&look.pages, room, cx)
            }
        };
        if self.files.len() > 1 {
            about.push(format!("{} of {}", self.index + 1, self.files.len()));
        }
        let said = match self.said.clone() {
            _ if self.is_busy => Some(progress_ring_on("busy", px(22.), white()).into_any_element()),
            said => said.map(|(tone, words)| Notice::new(tone, words).into_any_element()),
        };
        let said = said.map(|said| {
            let said = div().p(px(6.)).rounded(px(10.)).bg(black().opacity(0.75)).child(said);
            div().absolute().bottom(px(20.)).left_0().right_0().flex().justify_center().child(said)
        });
        let (before, next) = (self.arrow(false, cx), self.arrow(true, cx));
        div()
            .id("viewer")
            .role(Role::Dialog)
            .aria_label(file.name.clone())
            .track_focus(&self.focus)
            .occlude()
            .flex()
            .flex_col()
            .w(all.width)
            .h(all.height)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.bar(about, cx))
            .child(div().relative().flex_1().min_h_0().child(content).children(before).children(next).children(said))
    }
}
