//! Where people write to the AI.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use gpui_kit::base::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
use gpui_kit::base::motion::transition;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, ClipboardEntry, ClipboardItem, Context, EntityId, EventEmitter, ExternalPaths, Focusable,
    Image, ImageFormat, Pixels, Role, SharedString, Subscription, Task, Window, div, img, px, white,
};
use hub_app::{DraggedFiles, Offer, ask_files, ask_folder, half_written, keep_half_written};
use hub_client::protocol::ai::{Computer, Content, Freedom};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Picked, StyledText, go_on_with, menu, smooth, well};

use crate::{
    hands::{self, name},
    look,
    mention::{self, Mention},
    motion::quick,
    transcript::WIDTH,
};

pub struct Composer {
    text: gpui_kit::Entity<TextareaState>,
    pictures: Vec<Arc<Image>>,
    /// The AI is busy, so the button stops it as long as nothing is written.
    pub is_working: bool,
    /// The AI asked something, and what is written here is the answer.
    pub is_answering: bool,
    /// Where the AI may work.
    pub computer: Option<Computer>,
    /// Where what somebody has begun to write waits for them, and the pictures of the places that are not in view.
    place: Place,
    aside: HashMap<SharedString, Vec<Arc<Image>>>,
    /// What the empty field says when nothing is going on.
    pub invites: SharedString,
    hint: SharedString,
    /// A file of the folder that somebody is about to mention.
    mention: Option<Mention>,
    /// The draft and the folder in which the mentioned files were looked up.
    looked_up: Option<(SharedString, PathBuf)>,
    /// The @ that they do not want to have help with.
    left_alone: Option<usize>,
    _looks: Option<Task<()>>,
    _typing: Subscription,
}

pub enum Said {
    Send(Vec<Content>),
    Stop,
    /// The person wants the AI to work in a folder on this computer.
    WorkIn(Where),
    /// How much the AI may do there without a question.
    Freely(Freedom),
}

pub enum Where {
    /// In one that is made for it.
    New,
    Folder(PathBuf),
}

/// What somebody writes about: a chat, or one that they are about to begin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// What tells it apart from others. A chat has no name of its own at first, but it is the same one before and after.
    pub is: Option<EntityId>,
    pub name: SharedString,
}

impl EventEmitter<Said> for Composer {}

/// How wide the field is where there is room, and what stands over and under it before a chat begins.
pub const WIDEST: f32 = WIDTH + 24.;

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(25.);
/// What the largest models accept. Pictures beyond that would be refused after a long wait.
const LARGEST_PICTURE: usize = 5_000_000;

impl Composer {
    pub fn new(place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let begun = half_written(&place.name, cx).unwrap_or_default();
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
                keep_half_written(&this.place.name, text, cx);
                this.look_for_mention(cx);
                cx.notify();
            }
            InputEvent::Blur => {
                this.mention = None;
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
            place,
            aside: HashMap::new(),
            invites: "Ask anything".into(),
            hint: SharedString::default(),
            mention: None,
            looked_up: None,
            left_alone: None,
            _looks: None,
            _typing: typing,
        }
    }

    /// Whoever looks at something else finds what they have begun to write there.
    pub fn stand_at(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.place == place {
            return;
        }
        let before = std::mem::replace(&mut self.place, place);
        let text = self.text.read(cx).value();
        if before.is.is_some() && before.is == self.place.is {
            // It only has another name now.
            keep_half_written(before.name, "", cx);
            return keep_half_written(&self.place.name, text, cx);
        }
        let pictures = self.aside.remove(&self.place.name).unwrap_or_default();
        self.aside.insert(before.name, std::mem::replace(&mut self.pictures, pictures));
        let begun = half_written(&self.place.name, cx).unwrap_or_default();
        if text != begun {
            self.text.update(cx, |text, cx| go_on_with(begun, text, window, cx));
        }
        cx.notify();
    }

    /// Puts back what did not get to the hub, so that nobody has to write it again.
    pub fn give_back(&mut self, content: Vec<Content>, window: &mut Window, cx: &mut Context<Self>) {
        for one in content {
            match one {
                Content::Text { text } => {
                    let since = self.text.read(cx).value();
                    let all = if since.trim().is_empty() { text } else { format!("{text}\n{since}") };
                    self.text.update(cx, |field, cx| go_on_with(all, field, window, cx));
                }
                Content::Image { media_type, data } => {
                    let format = ImageFormat::from_mime_type(&media_type);
                    if let Some((format, bytes)) = format.zip(STANDARD.decode(data).ok()) {
                        self.pictures.push(Arc::new(Image::from_bytes(format, bytes)));
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    /// The folder that the AI works in, if it is on this computer.
    fn folder(&self, cx: &Context<Self>) -> Option<PathBuf> {
        let computer = self.computer.as_ref().filter(|computer| hands::is_here(computer, cx))?;
        Some(PathBuf::from(&computer.folder))
    }

    /// A draft is kept as plain text, so whoever comes back to it has its files looked up again.
    fn look_up_mentions(&mut self, cx: &mut Context<Self>) {
        let place = self.folder(cx).map(|folder| (self.place.name.clone(), folder));
        if self.looked_up == place {
            return;
        }
        self.looked_up = place.clone();
        let text = self.text.read(cx).value();
        let Some((_, folder)) = place.filter(|_| text.contains('@')) else { return };
        cx.spawn(async move |this, cx| {
            let is_there = move |path: &str| !path.contains("..") && folder.join(path).exists();
            let content = cx.background_executor().spawn(async move { mention::written(&text, is_there) }).await;
            // Somebody may have gone on writing, and then it does not fit any more.
            let _ = this.update(cx, |this, cx| this.text.update(cx, |text, cx| text.set_tokens(content, cx)));
        })
        .detach();
    }

    fn look_for_mention(&mut self, cx: &mut Context<Self>) {
        let text = self.text.read(cx);
        let value = text.value();
        let is_new = |at: usize| !text.tokens().iter().any(|token| token.range().start == at);
        let range = mention::typed(&value, text.cursor()).filter(|range| is_new(range.start));
        if range.as_ref().map(|range| range.start) != self.left_alone {
            self.left_alone = None;
        }
        let range = range.filter(|_| self.left_alone.is_none());
        let Some((folder, range)) = self.folder(cx).zip(range) else {
            (self.mention, self._looks) = (None, None);
            return;
        };
        let words = value[range.start + 1..range.end].to_owned();
        let known = self.mention.as_ref().map(|mention| mention.files.clone());
        self._looks = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move {
                let files = known.unwrap_or_else(|| Arc::new(hub_local::names(&folder)));
                (mention::find(&files, &words), files)
            });
            let (offers, files) = found.await;
            let _ = this.update(cx, |this, cx| {
                this.mention = Some(Mention { range, files, offers, at: 0 });
                cx.notify();
            });
        }));
    }

    pub(crate) fn mention_offer(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mention) = self.mention.take() else { return };
        if let Some(path) = mention.offers.get(index) {
            self.write_mention(path, Some(mention.range), window, cx);
        }
    }

    /// Puts a file in the place of `range`, or where the cursor is.
    fn write_mention(&mut self, path: &str, range: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            let range = range.unwrap_or_else(|| text.selected_range());
            match text.replace_range_with_token(range, mention::token(path), window, cx) {
                Ok(()) => text.insert(" ", window, cx),
                Err(error) => tracing::warn!("A file cannot be mentioned: {error:?}"),
            }
        });
        cx.notify();
    }

    /// The list, if it has something to offer. Then it gets the keys instead of the text.
    fn offers(&mut self, cx: &mut Context<Self>) -> Option<&mut Mention> {
        let mention = self.mention.as_mut().filter(|mention| !mention.offers.is_empty())?;
        cx.stop_propagation();
        cx.notify();
        Some(mention)
    }

    fn begin_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            let before = text.value()[..text.cursor()].chars().next_back();
            text.insert(if before.is_none_or(char::is_whitespace) { "@" } else { " @" }, window, cx);
        });
        self.look_for_mention(cx);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(mention) = self.offers(cx) {
            mention.step(by);
        }
    }

    fn take_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.offers(cx).map(|mention| mention.at) {
            self.mention_offer(at, window, cx);
        }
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
        keep_half_written(&self.place.name, "", cx);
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
                    let format = picture_format(&path)?;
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
        let chosen = ask_folder("Select a folder", window);
        cx.spawn(async move |this, cx| {
            if let Some(folder) = chosen.await {
                let _ = this.update(cx, |_, cx| cx.emit(Said::WorkIn(Where::Folder(folder))));
            }
        })
        .detach();
    }

    /// Folders are for the AI to work in, and pictures to look at. Where it works in a folder already, everything else
    /// goes into that one.
    pub fn drop_in(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder(cx);
        let is_inside = |path: &Path| folder.as_ref().is_some_and(|folder| path.starts_with(folder));
        if let Some(folder) = paths.iter().find(|path| path.is_dir() && !is_inside(path)) {
            return cx.emit(Said::WorkIn(Where::Folder(folder.clone())));
        }
        let (pictures, others): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|path| is_picture(path));
        self.add_pictures(pictures, cx);
        let Some(folder) = folder.filter(|_| !others.is_empty()) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let brought = cx.background_executor().spawn(async move {
                let bring = |file: PathBuf| {
                    let name = hub_local::bring_in(&folder, &file);
                    name.inspect_err(|error| tracing::warn!("{} cannot be copied: {error}", file.display())).ok()
                };
                others.into_iter().filter_map(bring).collect::<Vec<_>>()
            });
            let brought = brought.await;
            let _ = this.update_in(cx, |this, window, cx| {
                for name in brought {
                    this.write_mention(&name, None, window, cx);
                }
                this.focus(window, cx);
            });
        })
        .detach();
    }

    /// What can go along with the words: pictures, or a folder on this computer to work in.
    fn more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.computer.is_some() && self.folder(cx).is_none() {
            let add = Button::icon_only("more", Icon::Attach, "Add pictures");
            return add
                .on_click(cx.listener(|this, _, window, cx| this.choose_pictures(window, cx)))
                .into_any_element();
        }
        if self.computer.is_some() {
            let this = cx.weak_entity();
            let options = vec![
                Picked::from("Add pictures").icon(Icon::Attach),
                Picked::from("Mention a file").icon(Icon::Named("at")).note("Or type @"),
            ];
            let trigger = Button::icon_only("more", Icon::Add, "Add pictures or files");
            return menu("more", trigger, Anchor::BottomLeft, options, move |index, window, cx| {
                // The menu gives the focus back to its button when it closes, and people want to write now.
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.focus(window, cx);
                        match index {
                            0 => this.choose_pictures(window, cx),
                            _ => this.begin_mention(window, cx),
                        }
                    });
                });
            })
            .into_any_element();
        }
        let options = vec![
            Picked::from("Add pictures").icon(Icon::Attach),
            Picked::from("New folder").icon(Icon::Named("folder-add")).heading("Work in a folder on this computer"),
            Picked::from("Open folder").icon(Icon::Folder),
        ];
        let this = cx.weak_entity();
        let trigger = Button::icon_only("more", Icon::Add, "Add pictures or a folder");
        menu("more", trigger, Anchor::BottomLeft, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| match index {
                0 => this.choose_pictures(window, cx),
                1 => cx.emit(Said::WorkIn(Where::New)),
                _ => this.choose_folder(window, cx),
            });
            if index == 1 {
                return;
            }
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
        let place = match hands::is_here(computer, cx) {
            true => "on this computer".to_owned(),
            false => format!("on {}", computer.name),
        };
        div()
            .flex()
            .items_center()
            .max_w_full()
            .gap(px(8.))
            .h(px(30.))
            .px(px(11.))
            .rounded_full()
            .bg(c.selected)
            .text_size(style.metrics.body - px(1.))
            .child(Icon::Folder.size(px(14.)).flex_none().text_color(c.accent_text))
            .child(div().truncate().text_color(c.text).child(name(&computer.folder)))
            .child(div().flex_none().text_color(c.text_secondary).child(place))
    }

    /// How much the AI may do without a question. Only somebody at that computer can change it.
    fn freedom(&self, computer: &Computer, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let now = LEVELS.iter().position(|(level, ..)| *level == computer.freedom).unwrap_or(1);
        let (_, icon, words, _) = LEVELS[now];
        if !hands::is_here(computer, cx) {
            return div().text_caption(&style).text_color(style.colors.text_secondary).child(words).into_any_element();
        }
        let options = LEVELS.iter().enumerate().map(|(at, (_, icon, name, note))| {
            let one = Picked::from(*name).icon(*icon).note(*note).chosen(at == now);
            if at == 0 { one.heading("What the assistant can do without asking") } else { one }
        });
        let this = cx.weak_entity();
        let trigger = Button::new("freedom", words).icon(icon).kind(Kind::Subtle).small().opens_menu();
        menu("freedom-menu", trigger, Anchor::BottomLeft, options.collect(), move |index, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(Said::Freely(LEVELS[index].0)));
        })
        .into_any_element()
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
                this.hover(|this| this.opacity(0.9)).active(|this| this.opacity(0.75)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if stops { cx.emit(Said::Stop) } else { this.send(window, cx) }
                    },
                ))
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

/// How freely the AI may work in a folder.
const LEVELS: [(Freedom, Icon, &str, &str); 4] = [
    (Freedom::Look, Icon::Eye, "Read only", "Reads files and makes a plan, but changes nothing"),
    (Freedom::Ask, Icon::Shield, "Ask before changes", "Asks before each change and each command"),
    (Freedom::Files, Icon::Edit, "Edit files", "Edits files without asking, asks before running commands"),
    (
        Freedom::Everything,
        Icon::Sparkle,
        "Full access",
        "Edits files and runs commands, asks before leaving this folder",
    ),
];

fn picture_format(path: &Path) -> Option<ImageFormat> {
    let kind = path.extension()?.to_str()?.to_lowercase();
    ImageFormat::from_mime_type(&format!("image/{}", if kind == "jpg" { "jpeg" } else { &kind }))
}

/// One that models can look at, which drawings made of text are not.
fn is_picture(path: &Path) -> bool {
    picture_format(path).is_some_and(|format| format != ImageFormat::Svg)
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &gpui_kit::App) -> gpui_kit::FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look_up_mentions(cx);
        let style = cx.style();
        let c = &style.colors;
        let is_empty = self.is_empty(cx);
        let focused = self.text.focus_handle(cx).is_focused(window);
        let lit = transition("lit", if focused { 1.0_f32 } else { 0. }, quick(), window, cx);
        let hint: SharedString = match (self.is_answering, self.is_working) {
            (true, _) => "Your answer".into(),
            (_, true) => "Send a follow-up".into(),
            _ => self.invites.clone(),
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
                        .aria_label("Remove picture")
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pictures.remove(index);
                            cx.notify();
                        }))
                        .child(Icon::Close.size(px(12.))),
                )
        });
        let pictures: Vec<_> = pictures.collect();
        let more = self.more_menu(cx);
        let place = self.computer.as_ref().map(|computer| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .pt(px(6.))
                .px(px(8.))
                .child(self.place(computer, cx))
                .child(self.freedom(computer, cx))
        });
        let dropped = c.selected;
        let top = self.text.read(cx).input_bounds().top();
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("Message")
            .on_paste(move |item, _, cx| this.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false))
            .token(mention::chip)
            .px(px(0.))
            .py(px(0.))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style));

        div()
            .id("composer")
            .relative()
            .w_full()
            .max_w(px(WIDEST))
            .rounded(RADIUS)
            .child(well(RADIUS, lit))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(5.))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.drop_in(paths.paths(), window, cx)))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|_, files: &DraggedFiles, window, cx| {
                let brought = files.bring(cx);
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(paths) = brought.await else { return };
                    let _ = this.update_in(cx, |this, window, cx| this.drop_in(&paths, window, cx));
                })
                .detach();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(-1, cx)))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| this.take_offer(window, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.take_offer(window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if let Some(start) = this.offers(cx).map(|mention| mention.range.start) {
                    (this.mention, this.left_alone) = (None, Some(start));
                }
            }))
            .children(self.mention.as_ref().and_then(|mention| mention.list(top, cx)))
            .child(smooth("place").in_gap(px(10.)).children(place))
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
