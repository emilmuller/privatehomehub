//! Where people write to the AI.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use gpui_kit::base::motion::transition;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, ClipboardEntry, ClipboardItem, Context, EventEmitter, ExternalPaths, Focusable, Image, Pixels,
    Role, SharedString, Subscription, Window, div, img, px, white,
};
use hub_app::{Account, DraggedFiles, Offer, ask_files, ask_folder, half_written, keep_half_written};
use hub_client::protocol::ai::{Computer, Content};
use hub_ui::{ActiveStyle, Button, Icon, Picked, StyledText, go_on_with, menu, smooth, well};

use crate::{hands::Hands, look, motion::quick, transcript::WIDTH};

pub struct Composer {
    text: gpui_kit::Entity<TextareaState>,
    pictures: Vec<Arc<Image>>,
    /// The AI is busy, so the button stops it as long as nothing is written.
    pub is_working: bool,
    /// The AI asked something, and what is written here is the answer.
    pub is_answering: bool,
    /// Where the AI may work.
    pub computer: Option<Computer>,
    hint: SharedString,
    _typing: Subscription,
}

pub enum Said {
    Send(Vec<Content>),
    Stop,
    /// The person picked a folder on this computer for the AI, or wants it to stop working in one.
    WorkIn(Option<PathBuf>),
}

impl EventEmitter<Said> for Composer {}

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(25.);
/// Where what somebody has begun to write waits for them.
const PLACE: &str = "assistant";

/// What the largest models accept. Pictures beyond that would be refused after a long wait.
const LARGEST_PICTURE: usize = 5_000_000;

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let begun = half_written(PLACE, cx).unwrap_or_default();
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true);
            go_on_with(begun, &mut text, window, cx);
            text
        });
        let typing = cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            InputEvent::PressEnter { .. } => {}
            InputEvent::Change => {
                let text = this.text.read(cx).value();
                keep_half_written(PLACE, text, cx);
                cx.notify();
            }
            _ => cx.notify(),
        });
        Self {
            text,
            pictures: Vec::new(),
            is_working: false,
            is_answering: false,
            computer: None,
            hint: SharedString::default(),
            _typing: typing,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    fn is_empty(&self, cx: &Context<Self>) -> bool {
        self.pictures.is_empty() && self.text.read(cx).value().trim().is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_empty(cx) {
            return;
        }
        let words = self.text.read(cx).value().trim().to_owned();
        let pictures = std::mem::take(&mut self.pictures).into_iter().map(|picture| Content::Image {
            media_type: picture.format.mime_type().into(),
            data: STANDARD.encode(&picture.bytes),
        });
        let words = (!words.is_empty()).then_some(Content::Text { text: words });
        cx.emit(Said::Send(pictures.chain(words).collect()));
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        keep_half_written(PLACE, "", cx);
        cx.notify();
    }

    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut found = false;
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry
                && image.bytes.len() <= LARGEST_PICTURE
            {
                self.pictures.push(Arc::new(image.clone()));
                found = true;
            }
        }
        if found {
            cx.notify();
        }
        found
    }

    fn choose_pictures(&mut self, window: &Window, cx: &mut Context<Self>) {
        let offer = Offer("Pictures", &["jpg", "jpeg", "png", "gif", "webp"]);
        let chosen = ask_files("Show pictures", Some(offer), window);
        cx.spawn(async move |this, cx| {
            let paths = chosen.await;
            let _ = this.update(cx, |this, cx| this.add_pictures(paths, cx));
        })
        .detach();
    }

    fn add_pictures(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let read = cx.background_executor().spawn(async move {
                let read = paths.into_iter().filter_map(|path| {
                    let kind = path.extension()?.to_str()?.to_lowercase();
                    let kind = if kind == "jpg" { "jpeg".to_owned() } else { kind };
                    let format = gpui_kit::ImageFormat::from_mime_type(&format!("image/{kind}"))?;
                    let bytes = std::fs::read(path).ok().filter(|bytes| bytes.len() <= LARGEST_PICTURE)?;
                    Some(Arc::new(Image::from_bytes(format, bytes)))
                });
                read.collect::<Vec<_>>()
            });
            let pictures = read.await;
            let _ = this.update(cx, |this, cx| {
                this.pictures.extend(pictures);
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let chosen = ask_folder("Choose a folder to work in", window);
        cx.spawn(async move |this, cx| {
            if let Some(folder) = chosen.await {
                let _ = this.update(cx, |_, cx| cx.emit(Said::WorkIn(Some(folder))));
            }
        })
        .detach();
    }

    /// Folders are for the AI to work in, and pictures to look at.
    pub fn drop_in(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        match paths.iter().find(|path| path.is_dir()) {
            Some(folder) => cx.emit(Said::WorkIn(Some(folder.clone()))),
            None => self.add_pictures(paths.to_vec(), cx),
        }
    }

    /// What can go along with the words: pictures, or a folder on this computer to work in.
    fn more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut known = Hands::of_the_ai(cx).read(cx).folders.mine();
        known.retain(|folder| folder.is_dir());
        known.truncate(5);
        let mut options = vec![Picked::from("Add pictures").icon(Icon::Attach)];
        let work = "Work in a folder on this computer";
        options.extend(known.iter().enumerate().map(|(place, folder)| {
            let one = Picked::from(format!("Work in {}", name(folder))).icon(Icon::Folder);
            let one = one.note(folder.to_string_lossy().into_owned());
            if place == 0 { one.divided() } else { one }
        }));
        options.push(match known.is_empty() {
            true => Picked::from(work).icon(Icon::Folder),
            false => Picked::from("Work in another folder").icon(Icon::Add),
        });
        let this = cx.weak_entity();
        let trigger = Button::icon_only("more", Icon::Add, "Add pictures, or a folder to work in");
        menu("more", trigger, Anchor::BottomLeft, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| match index.checked_sub(1).map(|index| known.get(index)) {
                None => this.choose_pictures(window, cx),
                Some(Some(folder)) => cx.emit(Said::WorkIn(Some(folder.clone()))),
                Some(None) => this.choose_folder(window, cx),
            });
            // The menu gives the focus back to its button when it closes, and people want to write now.
            let this = this.clone();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.focus(window, cx));
            });
        })
        .into_any_element()
    }

    /// Says where the AI works, for as long as it may.
    fn place(&self, computer: &Computer, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_here = cx.global::<Account>().me.device_id == computer.device_id;
        let place = if is_here { "on this computer".to_owned() } else { format!("on {}", computer.name) };
        div()
            .id("place")
            .flex()
            .items_center()
            .self_start()
            .max_w_full()
            .gap(px(8.))
            .h(px(30.))
            .pl(px(11.))
            .pr(px(3.))
            .rounded_full()
            .bg(c.selected)
            .text_caption(&style)
            .child(Icon::Folder.size(px(14.)).flex_none().text_color(c.accent_text))
            .child(div().truncate().text_color(c.text).child(name(Path::new(&computer.folder))))
            .child(div().flex_none().text_color(c.text_secondary).child(place))
            .child(
                div()
                    .id("leave")
                    .role(Role::Button)
                    .aria_label("Stop working in this folder")
                    .flex_none()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(c.text_secondary)
                    .hover(|this| this.bg(c.subtle_hover).text_color(c.text))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(Said::WorkIn(None));
                    }))
                    .child(Icon::Close.size(px(12.))),
            )
    }

    fn button(&self, is_empty: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let stops = self.is_working && is_empty;
        let is_ready = stops || !is_empty;
        let strength = transition("ready", if is_ready { 1.0_f32 } else { 0. }, quick(), window, cx);
        let square = transition("stops", if stops { 1.0_f32 } else { 0. }, quick(), window, cx);
        let name = if stops { "Stop" } else { "Send" };
        div()
            .id("send")
            .role(Role::Button)
            .aria_label(name)
            .relative()
            .flex_none()
            .size(px(38.))
            .m(px(1.))
            .rounded_full()
            .bg(style.colors.subtle_hover)
            .when(is_ready, |this| {
                this.cursor_pointer().hover(|this| this.opacity(0.9)).active(|this| this.opacity(0.75)).on_click(
                    cx.listener(
                        move |this, _, window, cx| {
                            if stops { cx.emit(Said::Stop) } else { this.send(window, cx) }
                        },
                    ),
                )
            })
            .child(div().absolute().inset_0().rounded_full().opacity(strength).bg(style.colors.accent))
            .child(div().absolute().inset_0().flex().items_center().justify_center().opacity(1. - square).child(
                Icon::Up.size(px(16.)).text_color(if is_ready {
                    style.colors.on_accent
                } else {
                    style.colors.text_disabled
                }),
            ))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(square)
                    .child(div().size(px(11.)).rounded(px(3.)).bg(style.colors.on_accent)),
            )
    }
}

/// The last part of a path, also of one from a computer with another system.
fn name(folder: &Path) -> String {
    let folder = folder.to_string_lossy();
    folder.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(&folder).to_owned()
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &gpui_kit::App) -> gpui_kit::FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_empty = self.is_empty(cx);
        let focused = self.text.focus_handle(cx).is_focused(window);
        let lit = transition("lit", if focused { 1.0_f32 } else { 0. }, quick(), window, cx);
        let hint: SharedString = match (self.is_answering, self.is_working) {
            (true, _) => "Your answer".into(),
            (_, true) => "Add something, or change its course".into(),
            _ => "Ask anything".into(),
        };
        if self.hint != hint {
            self.hint = hint.clone();
            self.text.update(cx, |text, cx| text.set_placeholder(hint, window, cx));
        }

        let pictures = self.pictures.iter().enumerate().map(|(index, picture)| {
            div()
                .relative()
                .size(px(72.))
                .rounded(px(12.))
                .overflow_hidden()
                .child(img(picture.clone()).size_full().object_fit(gpui_kit::ObjectFit::Cover).rounded(px(12.)))
                .child(
                    div()
                        .id(("remove", index))
                        .role(Role::Button)
                        .aria_label("Remove this picture")
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(gpui_kit::black().opacity(0.6))
                        .text_color(white())
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pictures.remove(index);
                            cx.notify();
                        }))
                        .child(Icon::Close.size(px(12.))),
                )
        });
        let pictures: Vec<_> = pictures.collect();
        let more = self.more_menu(cx);
        let place = self.computer.as_ref().map(|computer| self.place(computer, cx));
        let dropped = c.selected;
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("Message to the AI")
            .on_paste(move |item, _, cx| this.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false))
            .px(px(0.))
            .py(px(0.))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style));

        div()
            .id("composer")
            .relative()
            .w_full()
            .max_w(px(WIDTH + 24.))
            .rounded(RADIUS)
            .child(well(RADIUS, lit))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(5.))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.drop_in(paths.paths(), cx)))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|_, files: &DraggedFiles, _, cx| {
                let brought = files.bring(cx);
                cx.spawn(async move |this, cx| {
                    let Ok(paths) = brought.await else { return };
                    let _ = this.update(cx, |this, cx| this.drop_in(&paths, cx));
                })
                .detach();
            }))
            .child(
                smooth("place")
                    .in_gap(px(10.))
                    .children(place.map(|place| div().flex().pt(px(6.)).px(px(8.)).child(place))),
            )
            .child(
                smooth("pictures").in_gap(px(10.)).children(
                    (!pictures.is_empty())
                        .then(|| div().flex().flex_wrap().gap(px(8.)).pt(px(7.)).px(px(7.)).children(pictures)),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .child(div().flex().items_center().h(px(40.)).pl(px(2.)).text_color(c.text_secondary).child(more))
                    .child(div().flex_1().min_w_0().child(text))
                    .child(self.button(is_empty, window, cx)),
            )
    }
}
