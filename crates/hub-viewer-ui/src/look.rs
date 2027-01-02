//! Pictures and pages that aren't among the photos, one after the other, in a window of their own.

use std::{collections::HashMap, path::PathBuf, pin::Pin, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, RenderImage, ScrollEvent, ScrollHandle, SharedString, Task, Window, canvas, div, img, point, px,
    size, white,
};
use hub_app::{InTab, Print, Thing, ask_where_to, did_not_work, keep_clear, online_aside, open, print_when, say_here};
use hub_client::Error;
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, Button, FileIcon, Icon, Picked, Scrolls, Sign, StyledText,
    motion::{Appears, Moving, USUAL},
    open_menu, over_photo, progress_ring_on, shortcut, tools_height,
};
use hub_views::paper::{Picture, Sheet};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use uuid::Uuid;

use crate::{
    Bar, Fills, STRIP, Screen, Zoom, arrows, between, faint, filling, foot, go_on, light_of, room, strip, tool,
    top_shade,
};

/// Lines on paper are easy to read at this width.
const PAPER: f32 = 860.;
/// Around pages.
const EDGE: f32 = 24.;
const STEP: f32 = 1.5;
/// Letters on paper can be made smaller than they are at first, to see more of them at once.
const FARTHEST: f32 = 0.5;
const LARGEST: f32 = 8.;
/// How far a key moves the pages.
const LINE: f32 = 60.;
/// How large the window is where nobody knows how large the screen is, and at least.
const USUAL_SIZE: (f32, f32) = (1000., 740.);
const LEAST: (f32, f32) = (520., 380.);

/// Something that the hub does, and whether it worked.
pub type Work = Pin<Box<dyn Future<Output = Result<(), Error>> + Send>>;

/// One thing that somebody can look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item<W> {
    pub id: Uuid,
    /// The [`Thing`] that shows it, such as `mail:…`.
    pub key: SharedString,
    pub title: SharedString,
    /// Whatever else there is to say about it, such as who sent it and when.
    pub detail: SharedString,
    /// What the file is called.
    pub file: SharedString,
    /// It has pages to read, and isn't a photo.
    pub is_paper: bool,
    /// Whatever its source needs to find it.
    pub what: W,
}

/// What there is to see of an [`Item`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    Coming,
    /// The file is damaged or locked.
    Nothing,
    /// How the width of each page relates to its height. A photo has one.
    Pages(Vec<(u32, u32)>),
}

/// Everything somebody can look at from one place, such as a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content<W> {
    Coming,
    /// Why there is nothing.
    Failed(SharedString),
    Here(Vec<Item<W>>),
}

/// Knows what there is to look at, and brings it.
pub trait Source: Sized + 'static {
    type What: Clone + PartialEq + 'static;

    /// All of it as it is now, in order.
    fn content(&self, cx: &mut App) -> Content<Self::What>;
    fn look(&self, item: &Item<Self::What>, cx: &mut App) -> Look;
    /// The picture of a page if it is here, and otherwise it's fetched. A small one is for the row at the bottom.
    fn picture(&self, item: &Item<Self::What>, page: u32, is_large: bool, cx: &mut App) -> Option<Arc<RenderImage>>;
    /// Puts the file there.
    fn fetch(&self, item: &Item<Self::What>, cx: &App) -> Box<dyn FnOnce(PathBuf) -> Work + Send>;
    /// Puts a copy among the files that somebody has in the hub.
    fn keep(&self, item: &Item<Self::What>, cx: &App) -> Work;
    /// Has the window hear of changes, with `cx.observe(…, Looker::follow)`.
    fn watch(&self, cx: &mut Context<Looker<Self>>);
    /// Somebody looks at the first one. If more come before it that aren't here yet, this is the time to fetch them. It
    /// is asked often.
    fn more(&self, _: &mut App) {}
}

/// Shows one of the things that a source has, and leads to the others. `among` says what they are, see
/// [`Thing::to_look_at`].
pub fn looks_at<S: Source>(
    item: Uuid,
    (key, title, sign): (impl Into<SharedString>, impl Into<SharedString>, impl Into<Sign>),
    among: impl Into<SharedString>,
    source: impl Fn(&mut App) -> S + 'static,
) -> Thing {
    let sign = sign.into();
    let its = sign.clone();
    let make = move |window: &mut Window, cx: &mut App| {
        let (tab, source) = (InTab::here(window, cx), Rc::new(source(cx)));
        cx.new(|cx| Looker::new(item, source, its.clone(), tab, window, cx))
    };
    Thing::new(key, title, sign, USUAL_SIZE, make).least(LEAST.0, LEAST.1).to_look_at(among)
}

type Does<S> = fn(&mut Looker<S>, &mut Window, &mut Context<Looker<S>>);

/// What somebody waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Keeping,
    Downloading,
    Opening,
}

pub struct Looker<S: Source> {
    source: Rc<S>,
    content: Content<S::What>,
    /// The one in view. It may still be on its way.
    item: Uuid,
    index: usize,
    along: Moving,
    screen: Screen,
    /// For a photo.
    zoom: Zoom,
    /// The pages of a letter, and how large they are. 1 is easy to read.
    scroll: ScrollHandle,
    enlarged: f32,
    /// The colours of each photo.
    lights: HashMap<Uuid, Arc<RenderImage>>,
    opened: Instant,
    busy: Option<Busy>,
    sign: Sign,
    tab: InTab,
    /// What the tab says, so that it hears only of changes.
    told: Option<(SharedString, SharedString)>,
    focus: FocusHandle,
}

impl<S: Source> Fills for Looker<S> {
    fn screen(&mut self) -> &mut Screen {
        &mut self.screen
    }
}

impl<S: Source> Looker<S> {
    fn new(item: Uuid, source: Rc<S>, sign: Sign, tab: InTab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        source.watch(cx);
        cx.on_release(|this, cx| {
            for (_, light) in this.lights.drain() {
                cx.drop_image(light, None);
            }
        })
        .detach();
        let content = source.content(cx);
        let mut this = Self {
            source,
            content: Content::Coming,
            item,
            index: 0,
            along: Moving::at_rest(0.),
            screen: Screen::new(window),
            zoom: Zoom::default(),
            scroll: ScrollHandle::new(),
            enlarged: 1.,
            lights: HashMap::new(),
            opened: Instant::now(),
            busy: None,
            sign,
            tab,
            told: None,
            focus,
        };
        this.take(content, cx);
        this
    }

    fn items(&self) -> &[Item<S::What>] {
        if let Content::Here(items) = &self.content { items } else { &[] }
    }

    fn shown(&self) -> Option<&Item<S::What>> {
        self.items().get(self.index).filter(|item| item.id == self.item)
    }

    /// Something has changed about what there is, or a picture of it has come.
    pub fn follow<E>(&mut self, _: Entity<E>, cx: &mut Context<Self>) {
        let content = self.source.content(cx);
        if content != self.content {
            self.take(content, cx);
        }
        cx.notify();
    }

    fn take(&mut self, content: Content<S::What>, cx: &mut Context<Self>) {
        let was_here = self.shown().is_some();
        if let Content::Here(now) = &content {
            let at = match was_here {
                true => go_on(self.items(), self.index, now, |item| item.id),
                false => now.iter().position(|item| item.id == self.item),
            };
            match at {
                Some(at) => {
                    if self.item != now[at].id {
                        (self.zoom, self.scroll, self.enlarged) = (Zoom::default(), ScrollHandle::new(), 1.);
                    }
                    (self.item, self.index) = (now[at].id, at);
                    // The small ones are where they were, although there are more or fewer before them.
                    self.along = Moving::at_rest(at as f32);
                }
                // There was only this one, and somebody deleted it.
                None if was_here => {
                    return self.tab.close_by_itself(cx);
                }
                None => {}
            }
        } else if was_here {
            // What somebody looks at stays while nobody knows better.
            return;
        }
        self.content = content;
    }

    fn turn_to(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items().get(index).filter(|_| index != self.index) else { return };
        self.item = item.id;
        self.index = index;
        self.along.send(index as f32, USUAL, cx);
        (self.zoom, self.scroll, self.enlarged) = (Zoom::default(), ScrollHandle::new(), 1.);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.secondary(cx) || event.keystroke.modifiers.alt {
            return;
        }
        let page = self.scroll.bounds().size.height * 0.9;
        let is_paper = self.shown().is_some_and(|item| item.is_paper);
        match event.keystroke.key.as_str() {
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" => self.tab.close(window, cx),
            "f" => window.toggle_fullscreen(),
            "left" => self.turn_to(self.index.wrapping_sub(1), cx),
            "right" => self.turn_to(self.index + 1, cx),
            "+" | "=" => self.enlarge(STEP, cx),
            "-" => self.enlarge(1. / STEP, cx),
            "0" => self.enlarge(0., cx),
            "down" if is_paper => self.scroll_by(px(LINE), cx),
            "up" if is_paper => self.scroll_by(px(-LINE), cx),
            "pagedown" | "space" if is_paper => self.scroll_by(page, cx),
            "pageup" if is_paper => self.scroll_by(-page, cx),
            "home" if is_paper => self.scroll_by(px(-1e7), cx),
            "end" if is_paper => self.scroll_by(px(1e7), cx),
            "space" => self.turn_to(self.index + 1, cx),
            "home" => self.turn_to(0, cx),
            "end" => self.turn_to(self.items().len().saturating_sub(1), cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn scroll_by(&mut self, by: Pixels, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        let lowest = (-self.scroll.max_offset().y).min(px(0.));
        self.scroll.set_offset(point(offset.x, (offset.y - by).clamp(lowest, px(0.))));
        cx.notify();
    }

    /// `by` nothing goes back to how large it was at first.
    fn enlarge(&mut self, by: f32, cx: &mut Context<Self>) {
        if self.shown().is_some_and(|item| item.is_paper) {
            let to = if by == 0. { 1. } else { (self.enlarged * by).clamp(FARTHEST, LARGEST) };
            let by = to / self.enlarged;
            self.enlarged = to;
            // The same words stay in view.
            let offset = self.scroll.offset();
            self.scroll.set_offset(point(offset.x * by, offset.y * by));
        } else if by == 0. {
            self.zoom.leave(cx);
        } else {
            self.zoom.by(by, None, cx);
        }
        cx.notify();
    }

    // What can be done with it

    /// Does something with the file in view, and says what came of it. `done` and `couldnt` are sentences.
    fn work(
        &mut self,
        busy: Busy,
        work: Task<Option<Result<(), Error>>>,
        done: Option<String>,
        couldnt: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(busy);
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                cx.notify();
            });
            cx.update(|cx| match (answer, done) {
                (Some(Ok(())), Some(done)) => say_here(done.into(), cx),
                (Some(Err(error)), _) => did_not_work(couldnt, &error, cx),
                _ => {}
            });
        })
        .detach();
        cx.notify();
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.shown().filter(|_| self.busy.is_none()).cloned() else { return };
        let kept = online_aside(cx, self.source.keep(&item, cx));
        let kept = cx.spawn(async move |_, _| Some(kept.await));
        let done = format!("Saved “{}” to your files.", item.file);
        self.work(Busy::Keeping, kept, Some(done), "Couldn't save the file.", cx);
    }

    /// Asks where on this computer it should go.
    fn download(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.shown().filter(|_| self.busy.is_none()).cloned() else { return };
        let asked = ask_where_to(&item.file, cx);
        let fetch = self.source.fetch(&item, cx);
        let downloaded = cx.spawn(async move |_, cx| {
            let path = asked.await?;
            Some(cx.update(|cx| online_aside(cx, fetch(path))).await)
        });
        let done = format!("Downloaded “{}”.", item.file);
        self.work(Busy::Downloading, downloaded, Some(done), "Couldn't download the file.", cx);
    }

    /// Opens it with whatever program somebody likes to use for it.
    fn open_elsewhere(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.shown().filter(|_| self.busy.is_none()).cloned() else { return };
        if !open::can_open(&item.file) {
            return self.download(cx);
        }
        let opened = open::open(item.id, &item.file, self.source.fetch(&item, cx), cx);
        let opened = cx.spawn(async move |_, _| Some(opened.await));
        self.work(Busy::Opening, opened, None, "Couldn't open the file.", cx);
    }

    /// Puts a photo on paper. The program that opens a document prints it, too.
    fn print(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.shown().cloned() else { return };
        let photo = if item.is_paper { None } else { self.source.picture(&item, 0, true, cx) };
        let Some(photo) = photo else { return self.open_elsewhere(cx) };
        print_when(async move { Ok(Sheet::pictures(item.title, &[on_paper(&photo)?])) }, cx);
    }

    fn menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown().is_none() {
            return;
        }
        let full = Icon::Named(if window.is_fullscreen() { "fullscreen-exit" } else { "fullscreen" });
        let printer = Icon::Named("printer");
        let all: [(Picked, Does<S>); 5] = [
            (Picked::from("Save to your files").icon(Icon::Folder), |this, _, cx| this.keep(cx)),
            (Picked::from("Download").icon(Icon::Download), |this, _, cx| this.download(cx)),
            (Picked::from("Open in another app").icon(Icon::Named("apart")), |this, _, cx| this.open_elsewhere(cx)),
            (Picked::from("Print").icon(printer).keys(shortcut("Ctrl+P")), |this, _, cx| this.print(cx)),
            (Picked::from("Full screen").icon(full).keys("F11").divided(), |_, window, _| window.toggle_fullscreen()),
        ];
        let (options, does): (Vec<Picked>, Vec<Does<S>>) = all.into_iter().unzip();
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| does[index](this, window, cx));
        };
        open_menu(at, options, pick, window, cx);
    }

    // Drawing

    /// The colours of a photo, as soon as the small one is here.
    fn light(&mut self, item: &Item<S::What>, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if item.is_paper {
            return None;
        }
        if !self.lights.contains_key(&item.id) {
            let light = light_of(&*self.source.picture(item, 0, false, cx)?)?;
            self.lights.insert(item.id, light);
        }
        self.lights.get(&item.id).cloned()
    }

    /// The best picture of a page that is here. The small one stands in while the large one comes out of it.
    fn picture(&self, item: &Item<S::What>, page: u32, cx: &mut App) -> Vec<AnyElement> {
        let large = self.source.picture(item, page, true, cx);
        let small = if large.is_none() { self.source.picture(item, page, false, cx) } else { None };
        let whole = |picture| img(picture).absolute().inset_0().size_full();
        let id = SharedString::from(format!("{}-{page}", item.id));
        let small = small.map(|small| whole(small).into_any_element());
        small.into_iter().chain(large.map(|large| whole(large).appears(id).into_any_element())).collect()
    }

    fn photo(
        &mut self,
        item: &Item<S::What>,
        shape: (u32, u32),
        room: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (width, height) = (shape.0.max(1) as f32, shape.1.max(1) as f32);
        // A small picture doesn't get much larger than it is.
        let most = 1.5 / window.scale_factor();
        let fit = (room.size.width.as_f32() / width).min(room.size.height.as_f32() / height).min(most);
        let (place, zoom) = self.zoom.place(size(px(width * fit), px(height * fit)), room, window, cx);
        let middle = room.center();
        let radius = if zoom > 1. || self.screen.is_full() { 0. } else { 6. };
        let photo = div()
            .absolute()
            .left(place.origin.x)
            .top(place.origin.y)
            .w(place.size.width)
            .h(place.size.height)
            .rounded(px(radius))
            .overflow_hidden()
            .children(self.picture(item, 0, cx));
        div()
            .id("photo")
            .absolute()
            .inset_0()
            .cursor(self.zoom.cursor())
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if this.zoom.follow_wheel(event, middle, cx) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    // Somebody who opened it with two clicks meant nothing else with the second.
                    if this.opened.elapsed() < Duration::from_millis(500) {
                        return;
                    }
                    if event.click_count == 2 {
                        // Back to all of it, or the whole screen for it.
                        if this.zoom.is_near() { this.zoom.leave(cx) } else { window.toggle_fullscreen() }
                    } else {
                        this.zoom.hold(event.position);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.zoom.drag(event.position, event.pressed_button == Some(MouseButton::Left)) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.zoom.let_go();
                    cx.notify();
                }),
            )
            .child(photo)
            .into_any_element()
    }

    fn page_width(&self, room: Bounds<Pixels>) -> f32 {
        (room.size.width.as_f32() - 2. * EDGE).min(PAPER) * self.enlarged
    }

    fn pages(
        &mut self,
        item: &Item<S::What>,
        shapes: &[(u32, u32)],
        room: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wide = self.page_width(room);
        let (top, high) = (-self.scroll.offset().y.as_f32(), room.size.height.as_f32());
        let mut from = EDGE;
        let pages = shapes.iter().zip(0..).map(|((width, height), page)| {
            let tall = wide * *height as f32 / (*width).max(1) as f32;
            // Only what somebody sees, and what comes next.
            let is_near = from < top + 2. * high && from + tall > top - high;
            from += tall + EDGE;
            let picture = if is_near { self.picture(item, page, cx) } else { Vec::new() };
            let paper = div().relative().flex_none().w(px(wide)).h(px(tall)).bg(white()).rounded(px(3.));
            paper.overflow_hidden().children(picture)
        });
        let pages: Vec<_> = pages.collect();
        let pages = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(EDGE))
            .min_w_full()
            .w(px(wide + 2. * EDGE))
            .py(px(EDGE))
            .children(pages);
        let scroll = div()
            .id(("pages", self.index))
            .size_full()
            .scrolls_both_ways()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if event.modifiers.secondary(cx) {
                    let turned = event.delta.pixel_delta(px(40.)).y.as_f32();
                    this.enlarge((turned / 400.).exp(), cx);
                    cx.stop_propagation();
                } else {
                    // Other pages come into view.
                    cx.notify();
                }
            }))
            .child(pages);
        let place = div().absolute().left(room.origin.x).top(room.origin.y).w(room.size.width).h(room.size.height);
        place.child(scroll).into_any_element()
    }

    /// The page in the middle of the window, from 1.
    fn page_in_view(&self, shapes: &[(u32, u32)], room: Bounds<Pixels>) -> usize {
        let wide = self.page_width(room);
        let middle = room.size.height.as_f32() / 2. - self.scroll.offset().y.as_f32();
        let mut until = EDGE;
        let before = shapes.iter().take_while(|(width, height)| {
            until += wide * *height as f32 / (*width).max(1) as f32 + EDGE;
            until < middle
        });
        (before.count() + 1).min(shapes.len())
    }

    fn bar(&self, page: Option<String>, window: &Window, cx: &mut Context<Self>) -> Bar {
        let Some(item) = self.shown() else { return Bar::new("", "") };
        let count = self.items().len();
        let of_all = (count > 1).then(|| format!("{} of {count}", self.index + 1));
        let detail: Vec<_> = page.into_iter().chain([item.detail.to_string()]).chain(of_all).collect();
        let detail = detail.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        let is_full = window.is_fullscreen();
        let full = Icon::Named(if is_full { "fullscreen-exit" } else { "fullscreen" });
        let busy = |what| self.busy == Some(what);
        let sees = vec![
            tool("farther", Icon::Named("zoom-out"), "Zoom out", cx, |this: &mut Self, _, cx| {
                this.enlarge(1. / STEP, cx);
            }),
            tool("closer", Icon::Named("zoom-in"), "Zoom in", cx, |this: &mut Self, _, cx| this.enlarge(STEP, cx)),
        ];
        let does = vec![
            tool("keep", Icon::Folder, "Save to your files", cx, |this: &mut Self, _, cx| this.keep(cx))
                .busy(busy(Busy::Keeping)),
            tool("download", Icon::Download, "Download", cx, |this: &mut Self, _, cx| this.download(cx))
                .busy(busy(Busy::Downloading)),
            tool("elsewhere", Icon::Named("apart"), "Open in another app", cx, |this: &mut Self, _, cx| {
                this.open_elsewhere(cx);
            })
            .busy(busy(Busy::Opening)),
        ];
        let screen = vec![tool("full", full, "Full screen", cx, |_: &mut Self, window, _| window.toggle_fullscreen())];
        Bar::new(item.title.clone(), detail).tools(sees).tools(does).tools(screen)
    }

    /// What stands there instead of something to see.
    fn words(&self, item: Option<&Item<S::What>>, words: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let icon = item.map(|item| FileIcon::of(&item.file).size(px(56.)));
        let open = item.map(|_| {
            Button::new("open-instead", "Open in another app")
                .on_click(cx.listener(|this, _, _, cx| this.open_elsewhere(cx)))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .px(px(24.))
            .children(icon)
            .child(div().text_body(&style).text_center().text_color(style.colors.text_secondary).child(words))
            .children(open)
            .into_any_element()
    }
}

impl<S: Source> Focusable for Looker<S> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<S: Source> Render for Looker<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Screen::follow(self, window, cx);
        // It is dark behind all of it, whether the app is light or dark.
        over_photo(cx, |cx| self.view(window, cx))
    }
}

impl<S: Source> Looker<S> {
    fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<S> {
        let (full, tools) = (self.screen.full(window, cx), self.screen.tools(window, cx));
        let whole = window.viewport_size();
        let top = tools_height(window, cx);
        let count = self.items().len();
        let foot = foot(window);
        let below = foot + if count > 1 { STRIP } else { 0. };
        keep_clear(px(below + 10.), window, cx);
        let around = Bounds::new(
            point(px(12.), top + px(6.)),
            size(whole.width - px(24.), whole.height - top - px(18. + below)),
        );
        let screen = Bounds::new(Point::default(), whole);
        let around = between(around, screen, full);

        let item = self.shown().cloned();
        let says = item.as_ref().map(|item| (item.key.clone(), item.title.clone()));
        if self.told != says
            && let Some((key, title)) = says.clone()
        {
            self.tab.shows(key, title, self.sign.clone(), window, cx);
            self.told = says;
        }
        let mut page = None;
        let ring = || {
            let ring = progress_ring_on("coming", px(28.), white());
            div().size_full().flex().items_center().justify_center().child(ring).into_any_element()
        };
        let content = match (&self.content, &item) {
            (Content::Coming, _) => ring(),
            (Content::Failed(why), _) => self.words(None, why.clone(), cx),
            (Content::Here(_), None) => self.words(None, "This file is no longer available".into(), cx),
            (Content::Here(_), Some(item)) => match self.source.look(item, cx) {
                Look::Coming => ring(),
                Look::Pages(shapes) if !shapes.is_empty() && !item.is_paper => {
                    self.photo(item, shapes[0], around, window, cx)
                }
                Look::Pages(shapes) if !shapes.is_empty() => {
                    if shapes.len() > 1 {
                        page = Some(format!("Page {} of {}", self.page_in_view(&shapes, around), shapes.len()));
                    }
                    let below_bar = Bounds::new(
                        point(px(0.), top * (1. - full)),
                        size(whole.width, whole.height - top * (1. - full) - px(below) * (1. - full)),
                    );
                    self.pages(item, &shapes, below_bar, cx)
                }
                _ => {
                    let words = "There is no preview. The file may be damaged or password-protected.";
                    self.words(Some(item), words.into(), cx)
                }
            },
        };
        if item.is_some() && self.index == 0 {
            self.source.more(cx);
        }
        // The next ones are there before anybody asks.
        for next in [self.index + 1, self.index.wrapping_sub(1)] {
            if let Some(next) = self.items().get(next).filter(|next| !next.is_paper).cloned() {
                drop(self.source.picture(&next, 0, true, cx));
            }
        }
        let light = item.as_ref().and_then(|item| self.light(item, cx));
        // What can't be seen shouldn't take clicks.
        let has_tools = tools > 0.02;
        let this = cx.entity();
        // Also over the buttons, which keep the pointer for themselves.
        let pointer = (full > 0.).then(|| {
            let hear = move |_, (), window: &mut Window, _: &mut App| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() {
                        this.update(cx, |this, cx| Screen::wake(this, event.position, cx));
                    }
                });
            };
            canvas(|_, _, _| {}, hear).absolute().size_0()
        });
        let along = self.along.at(window, cx);
        let has_shade = full > 0. || self.zoom.is_near();
        let width = whole.width.as_f32();
        let strip = (has_tools && count > 1).then(|| {
            let (source, items) = (self.source.clone(), self.items().to_vec());
            let small = move |n: usize, radius: Pixels, _: &mut Window, cx: &mut App| {
                let item = &items[n];
                let square = div().relative().size_full().rounded(radius).overflow_hidden();
                match source.picture(item, 0, false, cx) {
                    Some(picture) => square.child(filling(picture, radius, 1.)).into_any_element(),
                    None => square
                        .bg(faint(0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(FileIcon::of(&item.file).size(px(22.)))
                        .into_any_element(),
                }
            };
            strip(count, along, width, small, Self::turn_to, window, cx)
        });
        let sides = if has_tools { Some(arrows(self.index, count, Self::turn_to, cx)) } else { None };
        div()
            .id("looker")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, _: &Print, _, cx| this.print(cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.menu(event.position, window, cx)),
            )
            .child(room(light.map(|light| (light, 1.)), 0.5 + 0.5 * full))
            .child(content)
            .children(pointer)
            .children(sides.into_iter().flatten().map(|side| side.opacity(tools)))
            .when(has_shade && has_tools, |this| this.child(top_shade().opacity(tools)))
            .when(has_tools, |this| {
                let bar = self.bar(page, window, cx);
                this.child(div().absolute().inset_0().opacity(tools).child(bar))
            })
            .children(
                strip.map(|strip| div().absolute().left_0().right_0().bottom(px(foot)).opacity(tools).child(strip)),
            )
    }
}

/// As every browser knows it, whatever the file is.
fn on_paper(photo: &RenderImage) -> Result<Picture, Error> {
    let size = photo.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    let colors = photo.as_bytes(0).unwrap_or_default().chunks_exact(4).flat_map(|dot| [dot[2], dot[1], dot[0]]);
    let mut content = Vec::new();
    let drawn = RgbImage::from_raw(width, height, colors.collect()).unwrap_or_default();
    drawn.write_with_encoder(JpegEncoder::new_with_quality(&mut content, 92)).map_err(std::io::Error::other)?;
    Ok(Picture { kind: "image/jpeg", content, is_wide: width > height })
}
