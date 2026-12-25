//! Where people write to each other. Every chat has its own, so half a sentence waits where it was written.

mod speaking;

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use gpui_kit::base::motion::transition;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, BoxShadow, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Img, Pixels, RenderImage, Role, SharedString, Subscription, Window, div, img, px, relative, white,
};
use hub_app::{Account, ask_files, failure, half_written, keep_half_written, online, words::length};
use hub_chat_ui::{look, motion::quick};
use hub_client::{
    Prepared, Source,
    messenger::{Attachment, Content, Text},
};
use hub_ui::{
    ActiveStyle, Button, EmojiPicker, Icon, PickedEmoji, StyledText, flyout, go_on_with, high, progress_ring_on, well,
};
use speaking::{Speaking, Voice};
use uuid::Uuid;

use crate::{
    chats::Chats,
    how_long::{Done, HowLong, To},
    pictures::for_screen,
};

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(25.);

pub struct Composer {
    chat: Uuid,
    chats: Entity<Chats>,
    text: Entity<TextareaState>,
    picker: Entity<EmojiPicker>,
    /// For how long somebody wants to share where they are, while they are choosing it.
    sharing: Option<Entity<HowLong>>,
    files: Vec<Waiting>,
    about: Option<About>,
    /// What was there before somebody began to change an earlier message.
    draft: SharedString,
    /// Send was pressed while files were still on their way to the hub.
    leaves_soon: bool,
    /// While somebody records a voice message.
    speaking: Option<Speaking>,
    speaks: FocusHandle,
    _changes: [Subscription; 2],
}

/// Tells the conversation that something was sent.
pub struct Sent;

impl EventEmitter<Sent> for Composer {}

/// An earlier message that this one is about.
#[derive(Clone)]
pub enum About {
    Answer { message: Uuid, name: SharedString, text: SharedString },
    Edit { message: Uuid, text: SharedString },
}

/// A file that goes with the next message.
struct Waiting {
    id: usize,
    source: Source,
    voice: Option<Voice>,
    size: u64,
    small: Option<Arc<RenderImage>>,
    sent: Arc<AtomicU64>,
    state: State,
}

enum State {
    Sending,
    Ready(Box<Attachment>),
    Failed(SharedString),
}

fn place(chat: Uuid) -> String {
    format!("chat:{chat}")
}

impl Composer {
    pub fn new(chat: Uuid, chats: Entity<Chats>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            let text = TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true);
            let mut text = text.placeholder("Write a message");
            go_on_with(half_written(place(chat), cx).unwrap_or_default(), &mut text, window, cx);
            text
        });
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        let changes = [
            cx.subscribe_in(&text, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
                InputEvent::Change => {
                    if !matches!(this.about, Some(About::Edit { .. })) {
                        if !this.is_empty(cx) {
                            this.chats.read(cx).tell_writing(this.chat, cx);
                        }
                        this.keep(cx);
                    }
                    cx.notify();
                }
                _ => cx.notify(),
            }),
            cx.subscribe_in(&picker, window, |this, _, PickedEmoji(emoji), window, cx| {
                this.text.update(cx, |text, cx| text.insert(*emoji, window, cx));
                cx.notify();
            }),
        ];
        Self {
            chat,
            chats,
            text,
            picker,
            sharing: None,
            files: Vec::new(),
            about: None,
            draft: SharedString::default(),
            leaves_soon: false,
            speaking: None,
            speaks: cx.focus_handle(),
            _changes: changes,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    /// Puts words there to go on with. What somebody has written already stays.
    pub fn begin(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_about(window, cx);
        let before = self.text.read(cx).value().trim_end().to_owned();
        let text = if before.is_empty() { words.to_owned() } else { format!("{before}\n{words}") };
        self.text.update(cx, |field, cx| go_on_with(text, field, window, cx));
        self.keep(cx);
        self.focus(window, cx);
    }

    /// Whoever comes back later finds what they have begun to write.
    fn keep(&self, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value();
        keep_half_written(place(self.chat), text, cx);
    }

    fn is_empty(&self, cx: &App) -> bool {
        self.files.is_empty() && self.text.read(cx).value().trim().is_empty()
    }

    /// Answers or changes an earlier message.
    pub fn go_about(&mut self, about: About, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_about(window, cx);
        if let About::Edit { text, .. } = &about {
            self.draft = self.text.read(cx).value();
            self.text.update(cx, |field, cx| go_on_with(text.clone(), field, window, cx));
        }
        self.about = Some(about);
        self.focus(window, cx);
        cx.notify();
    }

    fn forget_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(About::Edit { .. }) = self.about.take() {
            let draft = std::mem::take(&mut self.draft);
            self.text.update(cx, |field, cx| go_on_with(draft, field, window, cx));
        }
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.text.read(cx).value().trim().to_owned();
        let answers = match &self.about {
            Some(About::Edit { message, text }) => {
                if !words.is_empty() && words != text.trim() {
                    let edit = Content::Edit { message: *message, text: words };
                    self.chats.read(cx).say(self.chat, edit);
                }
                self.forget_about(window, cx);
                return;
            }
            Some(About::Answer { message, .. }) => Some(*message),
            None => None,
        };
        if self.is_empty(cx) || self.files.iter().any(|file| matches!(file.state, State::Failed(_))) {
            return;
        }
        self.leaves_soon = self.files.iter().any(|file| matches!(file.state, State::Sending));
        if self.leaves_soon {
            cx.notify();
            return;
        }
        let files = std::mem::take(&mut self.files).into_iter().filter_map(|file| match file.state {
            State::Ready(file) => Some(*file),
            _ => None,
        });
        let content = Content::Text(Text { text: words, answers, files: files.collect() });
        self.about = None;
        self.chats.read(cx).say(self.chat, content);
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        self.keep(cx);
        cx.emit(Sent);
        cx.notify();
    }

    // Files

    pub fn add(&mut self, sources: Vec<Source>, window: &mut Window, cx: &mut Context<Self>) {
        for source in sources {
            self.wait_for(source, None, window, cx);
        }
        self.focus(window, cx);
        cx.notify();
    }

    fn wait_for(&mut self, source: Source, voice: Option<Voice>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.files.last().map_or(0, |file| file.id + 1);
        let (sent, state) = (Arc::default(), State::Sending);
        self.files.push(Waiting { id, source, voice, size: 0, small: None, sent, state });
        self.upload(id, window, cx);
    }

    fn file(&mut self, id: usize) -> Option<&mut Waiting> {
        self.files.iter_mut().find(|file| file.id == id)
    }

    /// Files go to the hub while somebody still writes, so that the message itself leaves at once.
    fn upload(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.file(id) else { return };
        file.state = State::Sending;
        let (source, voice, sent) = (file.source.clone(), file.voice.clone(), file.sent.clone());
        sent.store(0, Ordering::Relaxed);
        let session = Account::session(cx);
        let chat = self.chat;
        cx.spawn_in(window, async move |this, cx| {
            let prepared = cx.background_executor().spawn({
                let source = source.clone();
                async move { Prepared::new(&source) }
            });
            let mut prepared = match prepared.await {
                Ok(prepared) => prepared,
                Err(error) => {
                    let words = cx.update(|_, cx| failure(&hub_client::Error::Disk(error.into()), cx))?;
                    return this.update(cx, |this, cx| {
                        if let Some(file) = this.file(id) {
                            file.state = State::Failed(words);
                        }
                        cx.notify();
                    });
                }
            };
            if let Some(voice) = voice {
                prepared.seconds = Some(voice.seconds.round().max(1.) as u32);
                prepared.waves = Some(voice.waves);
            }
            this.update(cx, |this, cx| {
                if let Some(file) = this.file(id) {
                    file.size = prepared.size;
                    file.small = prepared.small.clone().map(for_screen);
                }
                cx.notify();
            })?;
            let count = move |bytes| sent.store(bytes, Ordering::Relaxed);
            let answer =
                cx.update(|_, cx| online(cx, async move { session.attach(chat, source, prepared, count).await }))?;
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                let state = match answer {
                    Ok(attachment) => State::Ready(Box::new(attachment)),
                    Err(error) => State::Failed(failure(&error, cx)),
                };
                if let Some(file) = this.file(id) {
                    file.state = state;
                }
                if this.leaves_soon {
                    this.send(window, cx);
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn drop_file(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(place) = self.files.iter().position(|file| file.id == id)
            && let State::Ready(file) = self.files.remove(place).state
        {
            let (session, chat) = (Account::session(cx), self.chat);
            online(cx, async move { session.take_back_chat_file(chat, file.id).await }).detach();
        }
        self.leaves_soon &= !self.files.is_empty();
        cx.notify();
    }

    fn ask_how_long(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sharing = is_open.then(|| {
            let (chat, chats) = (self.chat, self.chats.clone());
            let sharing = cx.new(|cx| HowLong::new(To::Chat(chat), None, chats, cx));
            cx.subscribe_in(&sharing, window, |this, _, Done, window, cx| {
                this.sharing = None;
                this.focus(window, cx);
                cx.emit(Sent);
                cx.notify();
            })
            .detach();
            sharing
        });
        cx.notify();
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = ask_files("Send files", None, window);
        cx.spawn_in(window, async move |this, cx| {
            let sources = chosen.await.into_iter().map(Source::File).collect();
            let _ = this.update_in(cx, |this, window, cx| this.add(sources, window, cx));
        })
        .detach();
    }

    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let sources = item.entries().iter().flat_map(|entry| match entry {
            ClipboardEntry::Image(image) => {
                let ending = image.format.mime_type().rsplit('/').next().unwrap_or("png");
                let content = image.bytes.clone().into();
                vec![Source::Memory { name: format!("Picture.{ending}"), content }]
            }
            ClipboardEntry::ExternalPaths(paths) => {
                paths.paths().iter().filter(|path| path.is_file()).cloned().map(Source::File).collect()
            }
            _ => Vec::new(),
        });
        let sources: Vec<Source> = sources.collect();
        let found = !sources.is_empty();
        if found {
            self.add(sources, window, cx);
        }
        found
    }

    // Drawing

    fn send_button(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_change = matches!(self.about, Some(About::Edit { .. }));
        let is_ready = self.speaking.as_ref().map_or_else(|| !self.is_empty(cx), Speaking::can_send);
        // Whoever has not written anything can say it.
        let speaks = !is_ready && !is_change && self.speaking.is_none();
        let strength = transition("ready", if is_ready { 1.0_f32 } else { 0. }, quick(), window, cx);
        let icon = match () {
            () if speaks => Icon::Named("microphone"),
            () if is_change => Icon::Check,
            () => Icon::Up,
        };
        let name = if speaks { "Record voice message" } else { "Send" };
        div()
            .id("send")
            .role(Role::Button)
            .aria_label(name)
            .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
            .relative()
            .flex_none()
            .size(px(38.))
            .mx(px(1.))
            // In the middle of a single line, however large the text is.
            .my((high(40.) - px(38.)) / 2.)
            .rounded_full()
            .bg(c.subtle_hover)
            .when(is_ready, |this| {
                this.hover(|this| this.opacity(0.92)).active(|this| this.opacity(0.78)).on_click(cx.listener(
                    |this, _, window, cx| {
                        cx.stop_propagation();
                        match this.speaking {
                            Some(_) => this.stop_speaking(true, window, cx),
                            None => this.send(window, cx),
                        }
                    },
                ))
            })
            .when(speaks, |this| {
                this.hover(|this| this.bg(c.subtle_pressed)).on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.speak(window, cx);
                }))
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .opacity(strength)
                    .bg(c.accent)
                    .shadow(vec![BoxShadow::new(px(0.), px(3.), c.accent.opacity(0.4)).blur_radius(px(12.))]),
            )
            .child(div().absolute().inset_0().flex().items_center().justify_center().child(if self.leaves_soon {
                progress_ring_on("leaves-soon", px(18.), c.on_accent).into_any_element()
            } else {
                let color = match () {
                    () if is_ready => c.on_accent,
                    () if speaks => c.text_secondary,
                    () => c.text_disabled,
                };
                icon.size(px(16.)).text_color(color).into_any_element()
            }))
    }

    /// The message this one is about, above the field.
    fn about(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let (icon, title, text) = match self.about.clone()? {
            About::Answer { name, text, .. } => (Icon::Reply, format!("Reply to {name}"), text),
            About::Edit { text, .. } => (Icon::Edit, "Edit message".to_owned(), text),
        };
        let strip = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pt(px(8.))
            .pl(px(14.))
            .pr(px(6.))
            .child(icon.size(px(16.)).text_color(c.accent_text))
            .child(div().w(px(2.)).h(px(32.)).rounded_full().bg(c.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_caption(&style).text_color(c.accent_text).child(title))
                    .child(div().text_caption(&style).truncate().child(one_line(&text))),
            )
            .child(
                Button::icon_only("forget-about", Icon::Close, "Cancel")
                    .on_click(cx.listener(|this, _, window, cx| this.forget_about(window, cx))),
            );
        Some(strip.into_any_element())
    }

    fn waiting(&self, file: &Waiting, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = file.id;
        let share = match file.state {
            State::Sending if file.size > 0 => file.sent.load(Ordering::Relaxed) as f32 / file.size as f32,
            State::Sending => 0.,
            _ => 1.,
        };
        if matches!(file.state, State::Sending) {
            window.request_animation_frame();
        }
        let has_failed = matches!(file.state, State::Failed(_));
        let inside = match (&file.small, &file.state) {
            (Some(small), _) => {
                let picture: Img = img(small.clone());
                div().size(px(76.)).child(picture.size_full().rounded(px(14.))).into_any_element()
            }
            (None, state) => {
                let words = match (state, &file.voice) {
                    (State::Failed(words), _) => words.clone(),
                    (_, Some(voice)) => length(voice.seconds).into(),
                    _ => hub_app::words::size(file.size as i64).into(),
                };
                let (icon, name) = match file.voice {
                    Some(_) => (Icon::Named("microphone"), "Voice message".into()),
                    None => (Icon::File, file.source.name()),
                };
                div()
                    .h(px(76.))
                    .w(px(212.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(16.))
                    .pr(px(30.))
                    .child(icon.size(px(24.)).text_color(c.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).truncate().child(name))
                            .child(div().text_caption(&style).truncate().child(words)),
                    )
                    .into_any_element()
            }
        };
        div()
            .id(("file", id))
            .relative()
            .flex_none()
            .rounded(px(14.))
            .overflow_hidden()
            .bg(c.control)
            .border_1()
            .border_color(if has_failed { c.critical } else { c.control_border })
            .child(inside)
            .when(share < 1., |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .right(px(10.))
                        .bottom(px(8.))
                        .h(px(4.))
                        .rounded_full()
                        .bg(gpui_kit::black().opacity(0.35))
                        .child(div().h_full().w(relative(share.max(0.06))).rounded_full().bg(c.accent)),
                )
            })
            .when(has_failed, |this| {
                this.on_click(cx.listener(move |this, _, window, cx| {
                    this.upload(id, window, cx);
                    cx.notify();
                }))
            })
            .child(
                div()
                    .id(("drop", id))
                    .role(Role::Button)
                    .aria_label("Remove attachment")
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(gpui_kit::black().opacity(0.55))
                    .hover(|this| this.bg(gpui_kit::black().opacity(0.8)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.drop_file(id, cx);
                    }))
                    .child(Icon::Close.size(px(12.)).plain().text_color(white())),
            )
            .into_any_element()
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_focused = self.text.focus_handle(cx).is_focused(window);
        let lit = transition("lit", if is_focused { 1.0_f32 } else { 0. }, quick(), window, cx);
        let speaking = self.speaking(window, cx);
        let files: Vec<AnyElement> = self.files.iter().map(|file| self.waiting(file, window, cx)).collect();
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("Message")
            .on_paste(move |item, window, cx| this.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or(false))
            .px(px(0.))
            .py(px(0.))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style));
        let picker = self.picker.clone();
        let emoji = flyout(
            "emoji",
            Button::icon_only("emoji-button", Icon::Named("react"), "Emoji"),
            Anchor::BottomRight,
            move |_, _| picker.clone(),
            cx,
        );
        let sharing = self.sharing.clone();
        let place = flyout(
            "place",
            Button::icon_only("place-button", Icon::Named("place"), "Share location"),
            Anchor::BottomRight,
            move |_, _| div().children(sharing.clone()),
            cx,
        )
        .open(self.sharing.is_some())
        .on_open_change(cx.listener(|this, is_open: &bool, window, cx| this.ask_how_long(*is_open, window, cx)));
        div()
            .id("composer")
            .relative()
            .w_full()
            .rounded(RADIUS)
            .child(well(RADIUS, lit))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(5.))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.about.is_some() {
                    this.forget_about(window, cx);
                    cx.stop_propagation();
                }
            }))
            .children(self.about(cx))
            .when(!files.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(8.)).pt(px(7.)).px(px(7.)).children(files))
            })
            .child(speaking.unwrap_or_else(|| {
                let attach = Button::icon_only("attach", Icon::Add, "Attach photos or files")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_files(window, cx)));
                let tools = div().flex().items_center().h(high(40.)).text_color(c.text_secondary);
                div()
                    .flex()
                    .items_end()
                    .child(tools.pl(px(2.)).child(attach))
                    .child(div().flex_1().min_w_0().px(px(4.)).child(text))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(high(40.))
                            .pr(px(4.))
                            .text_color(c.text_secondary)
                            .child(place)
                            .child(emoji),
                    )
                    .child(self.send_button(window, cx))
                    .into_any_element()
            }))
    }
}
