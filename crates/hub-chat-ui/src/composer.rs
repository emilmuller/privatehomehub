//! Where people write to the AI.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::base::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
use gpui_kit::base::motion::transition;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, App, ClipboardEntry, ClipboardItem, Context, EntityId, EventEmitter,
    ExternalPaths, Focusable, Pixels, Role, SharedString, Subscription, Task, Window, div, img, px, white,
};
use hub_app::{
    Account, DraggedFiles, HomeAssistant, ask_files, failure, half_written, keep_half_written, online, seen_by_icon,
};
use hub_client::protocol::{
    Audience, FileKind,
    ai::{Computer, Content, Freedom, computers::Ask},
};
use hub_ui::{
    ActiveStyle, Button, FileIcon, Icon, Kind, Mood, Picked, StyledText, go_on_with, halo, high, menu,
    motion::{mix, settle},
    progress_ring, smooth, well,
};

use uuid::Uuid;

use crate::{
    attached::{self, Attached, AttachedFile, Found},
    hands::{self, Where, name},
    mention::{self, Mention},
    motion::{quick, smooth as smooth_motion},
    talk::listening,
    transcript::WIDTH,
    workplace::Workplace,
};

pub struct Composer {
    text: gpui_kit::Entity<TextareaState>,
    /// What goes along with the words, in the order it came.
    attached: Vec<Attached>,
    /// Somebody pressed Send while a file was still being uploaded.
    sends_when_ready: bool,
    trouble: Option<SharedString>,
    /// The AI is busy, so the button stops it as long as nothing is written.
    pub is_working: bool,
    /// It is all that a small window has, which looks like a field then.
    pub is_bare: bool,
    /// What the assistant does, where its icon stands in the field.
    pub icon: Option<(Mood, usize)>,
    /// The AI asked something, and what is written here is the answer.
    pub is_answering: bool,
    /// Where the AI may work.
    pub computer: Option<Computer>,
    /// Where what somebody has begun to write waits for them, and what goes along in the places that are not in view.
    place: Place,
    aside: HashMap<SharedString, Vec<Attached>>,
    /// What the empty field says when nothing is going on.
    pub invites: SharedString,
    hint: SharedString,
    /// A file of the folder that somebody is about to mention.
    mention: Option<Mention>,
    /// The draft and the folder in which the mentioned files were looked up.
    looked_up: Option<(SharedString, Workplace)>,
    /// The @ that they do not want to have help with.
    left_alone: Option<usize>,
    _looks: Option<Task<()>>,
    _typing: Subscription,
}

pub enum Said {
    Send(Vec<Content>),
    Stop,
    /// The person wants the AI to work in a folder on one of their computers.
    WorkIn(Where),
    /// How much the AI may do there without a question.
    Freely(Freedom),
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

/// Larger files do not go to another computer.
const LARGEST_FILE: u64 = 16 << 20;

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(ROUND);
pub(crate) const ROUND: f32 = 25.;

impl Composer {
    /// It gets higher with what somebody writes, up to so many lines.
    pub fn new(place: Place, lines: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let begun = half_written(&place.name, cx).unwrap_or_default();
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).auto_grow(1, lines).submit_on_enter(true);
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
            attached: Vec::new(),
            sends_when_ready: false,
            trouble: None,
            is_working: false,
            is_answering: false,
            is_bare: false,
            icon: None,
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
        let attached = self.aside.remove(&self.place.name).unwrap_or_default();
        self.aside.insert(before.name, std::mem::replace(&mut self.attached, attached));
        // Whoever goes somewhere else before a file is there decides again when they are back.
        self.sends_when_ready = false;
        self.trouble = None;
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
                other => self.attached.extend(Attached::again(other)),
            }
        }
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    /// The folder that the AI works in.
    fn workplace(&self, cx: &mut Context<Self>) -> Option<Workplace> {
        self.computer.as_ref().map(|computer| Workplace::of(computer, cx))
    }

    /// Whether files go into the folder instead of along with the message. The one that a chat has got for itself is for what
    /// the AI makes.
    fn takes_files(&self) -> bool {
        self.computer.as_ref().is_some_and(|computer| !computer.is_own)
    }

    /// A draft is kept as plain text, so whoever comes back to it has its files looked up again.
    fn look_up_mentions(&mut self, cx: &mut Context<Self>) {
        let place = self.workplace(cx).map(|workplace| (self.place.name.clone(), workplace));
        if self.looked_up == place {
            return;
        }
        self.looked_up = place.clone();
        let text = self.text.read(cx).value();
        let Some((_, workplace)) = place.filter(|_| text.contains('@')) else { return };
        cx.spawn(async move |this, cx| {
            let is_there = move |path: &str| workplace.has(path);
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
        let Some((workplace, range)) = self.workplace(cx).zip(range) else {
            (self.mention, self._looks) = (None, None);
            return;
        };
        let words = value[range.start + 1..range.end].to_owned();
        let known = self.mention.as_ref().map(|mention| mention.files.clone());
        if known.is_none() {
            workplace.look_again(cx);
        }
        self._looks = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move {
                let files = known.unwrap_or_else(|| workplace.names());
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

    /// How many letters somebody has written, and not sent.
    pub fn written(&self, cx: &App) -> usize {
        self.text.read(cx).value().len()
    }

    fn is_empty(&self, cx: &Context<Self>) -> bool {
        self.attached.is_empty() && self.text.read(cx).value().trim().is_empty()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_empty(cx) {
            return;
        }
        if !self.attached.iter().all(Attached::is_ready) {
            self.sends_when_ready = true;
            return cx.notify();
        }
        self.sends_when_ready = false;
        self.trouble = None;
        let words = self.text.read(cx).value().trim().to_owned();
        let attached = std::mem::take(&mut self.attached);
        let attached: Vec<_> = attached.iter().filter_map(Attached::content).collect();
        let words = (!words.is_empty()).then_some(Content::Text { text: words });
        cx.emit(Said::Send(attached.into_iter().chain(words).collect()));
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        keep_half_written(&self.place.name, "", cx);
        cx.notify();
    }

    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut found = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    match attached::pasted(image) {
                        Some(Found::Picture(picture)) => self.attached.push(Attached::Picture(picture)),
                        Some(Found::File(path)) => self.upload(path, window, cx),
                        None => continue,
                    }
                    found = true;
                }
                ClipboardEntry::ExternalPaths(paths) if paths.paths().iter().any(|path| path.is_file()) => {
                    self.drop_in(paths.paths(), window, cx);
                    // The other entries are the same in another form.
                    return true;
                }
                _ => {}
            }
        }
        if found {
            cx.notify();
        }
        found
    }

    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = ask_files("Add photos and files", None, window);
        cx.spawn_in(window, async move |this, cx| {
            let paths = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| this.drop_in(&paths, window, cx));
        })
        .detach();
    }

    /// Pictures are for the AI to look at right away. Everything else is uploaded, and it reads that when it has to.
    fn add_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.spawn_in(window, async move |this, cx| {
            let found = cx.background_executor().spawn(async move { attached::read(paths) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                for one in found {
                    match one {
                        Found::Picture(picture) => this.attached.push(Attached::Picture(picture)),
                        Found::File(path) => this.upload(path, window, cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn upload(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let file = AttachedFile::on_its_way(&path);
        let (key, name) = (file.key, file.name.clone());
        self.attached.push(Attached::File(file));
        let answer = online(cx, attached::upload(Account::session(cx), path));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                match (answer, this.on_its_way(key)) {
                    (Ok(id), Some((all, place))) => {
                        if let Attached::File(file) = &mut all[place] {
                            file.id = Some(id);
                        }
                        if this.sends_when_ready {
                            this.send(window, cx);
                        }
                    }
                    // Taken out while it was on its way.
                    (Ok(id), None) => throw_away(id, cx),
                    (Err(error), place) => {
                        if let Some((all, place)) = place {
                            all.remove(place);
                        }
                        // Nothing goes out without what was meant to go along.
                        this.sends_when_ready = false;
                        let why = failure(&error, cx);
                        this.trouble = Some(format!("Couldn't upload {name}. {why}").into());
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Where a file is that is being uploaded, also after somebody went to another chat.
    fn on_its_way(&mut self, key: Uuid) -> Option<(&mut Vec<Attached>, usize)> {
        let is_it = |one: &Attached| matches!(one, Attached::File(file) if file.key == key);
        let all = std::iter::once(&mut self.attached).chain(self.aside.values_mut());
        all.into_iter().find_map(|all| all.iter().position(is_it).map(|place| (all, place)))
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Attached::File(AttachedFile { id: Some(id), was_there: false, .. }) = self.attached.remove(index) {
            throw_away(id, cx);
        }
        if self.attached.is_empty() {
            self.sends_when_ready = false;
        }
        cx.notify();
    }

    /// What is among the files of the hub already does not have to be uploaded again.
    pub fn add_known(&mut self, files: &DraggedFiles, window: &mut Window, cx: &mut Context<Self>) {
        if self.takes_files() {
            let brought = files.bring(cx);
            cx.spawn_in(window, async move |this, cx| {
                let Ok(paths) = brought.await else { return };
                let _ = this.update_in(cx, |this, window, cx| this.drop_in(&paths, window, cx));
            })
            .detach();
            return;
        }
        let (session, ids) = (Account::session(cx), files.ids.clone());
        let answer = online(cx, async move {
            let mut known = Vec::new();
            for id in ids.iter() {
                known.push(session.details(*id).await?.file);
            }
            Ok::<_, hub_client::Error>(known)
        });
        let dragged = files.clone();
        cx.spawn_in(window, async move |this, cx| {
            let known = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let known = match known {
                    Ok(known) => known,
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        return cx.notify();
                    }
                };
                let known = known.into_iter().filter(|file| file.kind != FileKind::Folder);
                let (pictures, files): (Vec<_>, Vec<_>) =
                    known.partition(|file| attached::is_picture(&file.name, file.size));
                this.attached
                    .extend(files.into_iter().map(|file| Attached::File(AttachedFile::known(file.id, file.name))));
                if !pictures.is_empty() {
                    let ids: Vec<_> = pictures.iter().map(|picture| picture.id).collect();
                    let brought = dragged.only(ids).bring(cx);
                    cx.spawn_in(window, async move |this, cx| {
                        let Ok(paths) = brought.await else { return };
                        let _ = this.update_in(cx, |this, window, cx| this.add_files(paths, window, cx));
                    })
                    .detach();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Folders are for the AI to work in. Everything else goes along with the message, except that what is no picture goes
    /// into the folder if the AI works in one already.
    pub fn drop_in(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let workplace = self.workplace(cx);
        let folder = workplace.as_ref().and_then(|workplace| workplace.here(""));
        let is_inside = |path: &Path| folder.as_ref().is_some_and(|folder| path.starts_with(folder));
        if let Some(folder) = paths.iter().find(|path| path.is_dir() && !is_inside(path)) {
            let folder = folder.to_string_lossy().into_owned();
            return cx.emit(Said::WorkIn(Where::Folder(hands::here(cx), folder)));
        }
        let Some(workplace) = workplace.filter(|_| self.takes_files()) else {
            return self.add_files(paths.to_vec(), window, cx);
        };
        let (pictures, others): (Vec<_>, Vec<_>) =
            paths.iter().cloned().partition(|path| attached::format_of(path).is_some());
        self.add_files(pictures, window, cx);
        for file in others {
            self.bring_in(&workplace, file, window, cx);
        }
    }

    /// Puts a file into the folder that the AI works in, wherever that is, and mentions it.
    fn bring_in(&mut self, workplace: &Workplace, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        let (computer, folder, is_here) = (workplace.computer, workplace.folder.clone(), workplace.is_here);
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let called = name.clone();
        let packed = cx.background_spawn(async move {
            if is_here {
                return Ok(Ask::BringIn { folder, file: file.to_string_lossy().into_owned() });
            }
            match std::fs::metadata(&file).map(|about| about.len()) {
                Ok(size) if size > LARGEST_FILE => Err("It's larger than 16 MB.".into()),
                _ => match std::fs::read(&file) {
                    Ok(data) => Ok(Ask::AddFile { folder, name, data: data.into() }),
                    Err(error) => Err(SharedString::from(error.to_string())),
                },
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let brought = match packed.await {
                Ok(ask) => match cx.update(|_, cx| hands::ask::<String>(computer, ask, cx)) {
                    Ok(brought) => brought.await,
                    Err(_) => return,
                },
                Err(why) => Err(why),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match brought {
                    Ok(name) => {
                        this.write_mention(&name, None, window, cx);
                        this.focus(window, cx);
                    }
                    Err(why) => this.trouble = Some(format!("Couldn't copy {called}. {why}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What can go along with the words: photos and files, or a folder to work in.
    fn more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        enum More {
            Files,
            Mention,
            Work(Where),
        }
        let mut options = vec![(Picked::from("Add photos and files").icon(Icon::Attach), More::Files)];
        if self.computer.is_some() {
            options.push((Picked::from("Mention a file").icon(Icon::Named("at")).note("Or type @"), More::Mention));
        }
        let name = if self.takes_files() {
            "Add photos and files"
        } else {
            let places = hands::places_to_work(true, cx);
            options.extend(places.into_iter().map(|(option, place)| (option, More::Work(place))));
            "Add photos, files or a folder"
        };
        let (options, picks): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let this = cx.weak_entity();
        let trigger = Button::icon_only("more", Icon::Add, name);
        menu("more", trigger, Anchor::BottomLeft, options, move |index, window, cx| {
            if let Some(More::Work(place)) = picks.get(index) {
                let place = place.clone();
                let _ = this.update(cx, |_, cx| cx.emit(Said::WorkIn(place)));
                return;
            }
            let mentions = matches!(picks.get(index), Some(More::Mention));
            // The menu gives the focus back to its button when it closes, and people want to write now.
            let this = this.clone();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.focus(window, cx);
                    if mentions { this.begin_mention(window, cx) } else { this.choose_files(window, cx) }
                });
            });
        })
        .into_any_element()
    }

    /// Something that goes along, with a button that takes it out again.
    fn attachment(&self, index: usize, one: &Attached, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let remove = |name: &'static str| {
            div()
                .id(("remove", index))
                .role(Role::Button)
                .aria_label(name)
                .flex_none()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove(index, cx);
                }))
                .child(Icon::Close.size(px(12.)))
        };
        match one {
            Attached::Picture(picture) => div()
                .relative()
                .size(px(72.))
                .rounded(px(12.))
                .overflow_hidden()
                .child(img(picture.clone()).size_full().object_fit(gpui_kit::ObjectFit::Cover).rounded(px(12.)))
                .child(
                    remove("Remove picture")
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .bg(gpui_kit::black().opacity(0.6))
                        .text_color(white()),
                )
                .into_any_element(),
            Attached::File(file) => {
                let front = match file.id {
                    Some(_) => FileIcon::of(&file.name).size(px(20.)).into_any_element(),
                    None => progress_ring(("uploading", index), px(18.), cx).into_any_element(),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .h(high(40.))
                    .max_w(px(280.))
                    .pl(px(12.))
                    .pr(px(9.))
                    .rounded(px(12.))
                    .bg(c.subtle_hover)
                    .child(div().flex_none().child(front))
                    .child(div().min_w_0().truncate().text_body(&style).child(file.name.clone()))
                    .child(remove("Remove file").text_color(c.text_secondary).hover(|this| this.bg(c.subtle_hover)))
                    .into_any_element()
            }
        }
    }

    /// Says where the AI works, for as long as it may.
    fn place(&self, computer: &Computer, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_here = hands::is_here(computer, cx);
        // Nobody has chosen the folder of a chat, so what counts is the computer.
        let (icon, words, note) = match computer.is_own {
            true => (Icon::Laptop, hands::name_of(computer, cx), None),
            false => (Icon::Folder, name(&computer.folder), Some(hands::on_which(computer, cx))),
        };
        let place = if computer.is_own { "Files from this chat are in" } else { "The assistant works in" };
        let hint = SharedString::from(format!("{place} {}", computer.folder));
        let off = (!hands::is_on(computer.device_id, cx))
            .then(|| div().flex_none().text_color(c.waiting_text).child(hands::OFF));
        let shown = computer.clone();
        div()
            .id("place")
            .flex()
            .items_center()
            .max_w_full()
            .gap(px(8.))
            .h(high(30.))
            .px(px(11.))
            .rounded_full()
            .bg(c.selected)
            .when(is_here, |this| {
                this.role(Role::Button)
                    .aria_label("Open the folder")
                    .cursor_pointer()
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(move |_, _, cx| hands::show_folder(&shown, cx))
            })
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .letters(style.metrics.caption)
            .child(icon.size(px(14.)).flex_none().text_color(c.accent_text))
            .child(div().truncate().text_color(c.text).child(words))
            .children(note.map(|note| div().flex_none().text_color(c.text_secondary).child(note)))
            .children(off)
    }

    /// How much the AI may do without a question. That computer decides, so it has to be on.
    fn freedom(&self, computer: &Computer, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let now = LEVELS.iter().position(|(level, ..)| *level == computer.freedom).unwrap_or(1);
        let (_, icon, words, _) = LEVELS[now];
        if !hands::is_on(computer.device_id, cx) {
            let words = div().pl(px(6.)).text_caption(&style).text_color(style.colors.text_secondary).child(words);
            return words.into_any_element();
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
            .mx(px(1.))
            // In the middle of a single line, however large the text is.
            .my((high(40.) - px(38.)) / 2.)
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

/// Somebody took it out of the message again.
fn throw_away(file: Uuid, cx: &mut gpui_kit::App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.move_to_trash(file).await });
    cx.spawn(async move |_| {
        // Then it stays among the files, where people can delete it themselves.
        let _ = answer.await;
    })
    .detach();
}

/// How freely the AI may work in a folder.
const LEVELS: [(Freedom, Icon, &str, &str); 4] = [
    (Freedom::Look, Icon::Eye, "Read only", "Reads files and makes a plan, but changes nothing"),
    (Freedom::Ask, Icon::Shield, "Ask before changes", "Asks before each change and each command"),
    (Freedom::Files, Icon::Edit, "Edit files", "Edits files without asking, asks before running commands"),
    (
        Freedom::Everything,
        Icon::Laptop,
        "Full access",
        "Edits files and runs commands, asks before leaving this folder",
    ),
];

impl Composer {
    /// Where a new chat begins, a light goes around the field once and stays there faintly.
    fn light(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        const GOES_AROUND: Duration = Duration::from_millis(1900);
        /// How long it takes until it's the brightest, as a part of that, and how much of it stays.
        const RISES: f32 = 0.3;
        const STAYS: f32 = 0.55;
        let is_new = if self.place.is.is_none() { 1.0_f32 } else { 0. };
        let light = transition("light", is_new, smooth_motion(), window, cx);
        let is_still = cx.reduce_motion();
        (light > 0.).then(|| {
            let whole = div().absolute().inset_0();
            whole.with_animation("goes-around", Animation::new(GOES_AROUND), move |this, t| {
                let t = if is_still { 1. } else { t };
                let bright = match t < RISES {
                    true => settle(t / RISES),
                    false => mix(1., STAYS, (t - RISES) / (1. - RISES)),
                };
                this.child(halo(RADIUS, light * bright, settle(t) * 0.7))
            })
        })
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> gpui_kit::FocusHandle {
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
        let bare = transition("bare", if self.is_bare { 1.0_f32 } else { 0. }, quick(), window, cx);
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

        let attached: Vec<_> =
            self.attached.iter().enumerate().map(|(index, one)| self.attachment(index, one, cx)).collect();
        let is_new = |one: &Attached| matches!(one, Attached::File(file) if !file.was_there);
        let saved = self.attached.iter().any(is_new).then(|| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(5.))
                .text_caption(&style)
                .text_color(c.text_secondary)
                .child(seen_by_icon(Audience::Private).size(px(12.)).flex_none())
                .child("Saved to your private files, in the folder “Paperwork”")
        });
        let more = div().flex().items_center().h(high(40.)).text_color(c.text_secondary).child(self.more_menu(cx));
        let icon = self.icon.map(|doing| {
            let (mood, letters) = listening(doing, self.written(cx));
            let icon = HomeAssistant::face("icon", px(28.), cx).mood(mood).letters(letters);
            div().flex().items_center().h(high(40.)).pl(px(7.)).pr(px(8.)).child(icon)
        });
        // The icon stands where people look for who listens.
        let (front, behind) = match icon {
            Some(icon) => (Some(icon), Some(more)),
            None => (Some(more.pl(px(2.))), None),
        };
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
        let trouble = self
            .trouble
            .clone()
            .map(|words| div().px(px(12.)).pt(px(4.)).text_caption(&style).text_color(c.critical).child(words));
        let dropped = c.selected;
        let top = self.text.read(cx).input_bounds().top();
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("Message")
            .on_paste(move |item, window, cx| this.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or(false))
            .token(mention::chip)
            .px(px(0.))
            .py(px(0.))
            .text_reading(&style);

        div()
            .id("composer")
            .relative()
            .w_full()
            .max_w(px(WIDEST))
            .rounded(RADIUS)
            .children(self.light(window, cx))
            .child(div().absolute().inset_0().opacity(1. - bare).child(well(RADIUS, lit)))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(5.))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.drop_in(paths.paths(), window, cx)))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| this.add_known(files, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(-1, cx)))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| this.take_offer(window, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.take_offer(window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if let Some(start) = this.offers(cx).map(|mention| mention.range.start) {
                    (this.mention, this.left_alone) = (None, Some(start));
                    // It closes only that, and not the window as well.
                    cx.stop_propagation();
                }
            }))
            .children(self.mention.as_ref().and_then(|mention| mention.list(top, cx)))
            .child(smooth("place").in_gap(px(10.)).children(place))
            .child(smooth("attached").in_gap(px(10.)).children((!attached.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(8.))
                    .pt(px(7.))
                    .px(px(7.))
                    .children(attached)
                    .children(saved)
            })))
            .child(smooth("trouble").in_gap(px(10.)).children(trouble))
            .child(
                div()
                    .flex()
                    .items_end()
                    .children(front)
                    .child(div().flex_1().min_w_0().child(text))
                    .children(behind)
                    .child(self.button(is_empty, window, cx)),
            )
    }
}
