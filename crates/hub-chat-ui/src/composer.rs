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
    ExternalPaths, Focusable, Image, Pixels, Role, SharedString, Subscription, Task, Window, div, img, px, white,
};
use hub_app::{
    Account, AskHub, DraggedFiles, HomeAssistant, ask_files, failure, half_written, keep_half_written, online,
    seen_by_icon, words::many,
};
use hub_client::protocol::{
    Audience, FileKind,
    ai::{
        Computer, Content, Freedom,
        computers::{Ask, THE_HUB},
    },
};
use hub_files_ui::{AttachFrom, choose_to_attach};
use hub_ui::{
    ActiveStyle, Button, CheckBox, FileIcon, Icon, Kind, Menu, Picked, Reachable, SendButton, Sends, StyledText,
    ToMessages, go_on_with, halo, high, menu,
    motion::{Moves as _, USUAL, ease, mix},
    progress_ring, smooth, writing_bar, writing_field, writing_height, writing_line, writing_tool,
};
use hub_views::{
    conversation::{
        Doing,
        begin::is_picture,
        listening,
        mention::{find, typed},
    },
    conversations::{FREEDOMS, freedom_in_words},
};
use uuid::Uuid;

use crate::{
    attached::{self, Attached, AttachedFile, Found},
    hands::{self, Where, name},
    mention::{self, Mention},
    signs::mood,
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
    now: Now,
    /// What the assistant does, where its icon stands in the field.
    icon: Option<(Doing, usize)>,
    /// What goes along in the places that are not in view.
    aside: HashMap<SharedString, Vec<Attached>>,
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

#[derive(Clone)]
pub enum Said {
    Send(Vec<Content>),
    Stop,
    /// The person wants the AI to work in a folder on one of their computers.
    WorkIn(Where),
    /// The same for a folder on another computer than the one where it mainly works.
    AlsoWorkIn(Where),
    /// Not there any more.
    Leave(Computer),
    /// How much the AI may do in one of its places without a question.
    Freely(Computer, Freedom),
    /// The message that is written again stays as it is.
    LeaveMessage,
    /// Whether what the assistant changed since that message goes away with the rest.
    UndoSince(bool),
}

/// What the field says about a message that somebody writes again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Editing {
    /// How many things the assistant changed since then that can be undone.
    pub changes: usize,
    pub undo: bool,
}

/// What somebody writes about: a chat, or one that they are about to begin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// What tells it apart from others. A chat has no name of its own at first, but it is the same one before and after.
    pub is: Option<EntityId>,
    pub name: SharedString,
}

/// What the page around the field tells it.
#[derive(Clone, PartialEq)]
pub struct Now {
    /// Where what somebody has begun to write waits for them.
    pub place: Place,
    /// Where the AI may work.
    pub computer: Option<Computer>,
    /// The other computers that it uses.
    pub also_on: Vec<Computer>,
    /// The AI is busy, so the button stops it as long as nothing is written.
    pub is_working: bool,
    /// The AI asked something, and what is written here is the answer.
    pub is_answering: bool,
    /// What the empty field says when nothing is going on.
    pub invites: SharedString,
    /// The name of the helper that hears what is written here. It works where the chat does that it helps.
    pub helper: Option<SharedString>,
    /// It is all that a small window has, which looks like a field then.
    pub is_bare: bool,
    /// What is written here takes the place of an earlier message.
    pub editing: Option<Editing>,
}

/// What did not get to the hub comes before what was written since.
fn before(text: String, since: &str) -> String {
    if since.trim().is_empty() { text } else { format!("{text}\n{since}") }
}

impl EventEmitter<Said> for Composer {}

/// How wide the field is where there is room, and what stands over and under it before a chat begins.
pub const WIDEST: f32 = WIDTH + 24.;

/// Larger files do not go to another computer.
const LARGEST_FILE: u64 = 16 << 20;

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(ROUND);
pub(crate) const ROUND: f32 = 18.;

impl Composer {
    /// It gets higher with what somebody writes, up to so many lines.
    pub fn new(now: Now, lines: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let begun = half_written(&now.place.name, cx).unwrap_or_default();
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
                keep_half_written(&this.now.place.name, text, cx);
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
            now,
            icon: None,
            aside: HashMap::new(),
            hint: SharedString::default(),
            mention: None,
            looked_up: None,
            left_alone: None,
            _looks: None,
            _typing: typing,
        }
    }

    pub fn set(&mut self, now: Now, window: &mut Window, cx: &mut Context<Self>) {
        self.stand_at(now.place.clone(), window, cx);
        self.now = now;
        cx.notify();
    }

    /// Shows in the field what the assistant does.
    pub fn show_icon(&mut self, doing: (Doing, usize), cx: &mut Context<Self>) {
        if self.icon.replace(doing) != Some(doing) {
            cx.notify();
        }
    }

    /// Whoever looks at something else finds what they have begun to write there.
    pub fn stand_at(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.now.place == place {
            return;
        }
        let before = std::mem::replace(&mut self.now.place, place);
        let text = self.text.read(cx).value();
        if before.is.is_some() && before.is == self.now.place.is {
            // It only has another name now.
            keep_half_written(before.name, "", cx);
            return keep_half_written(&self.now.place.name, text, cx);
        }
        let attached = self.aside.remove(&self.now.place.name).unwrap_or_default();
        self.aside.insert(before.name, std::mem::replace(&mut self.attached, attached));
        // Whoever goes somewhere else before a file is there decides again when they are back.
        self.sends_when_ready = false;
        self.trouble = None;
        let begun = half_written(&self.now.place.name, cx).unwrap_or_default();
        if text != begun {
            self.text.update(cx, |text, cx| go_on_with(begun, text, window, cx));
        }
        cx.notify();
    }

    /// Forgets what is written in this place.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.attached.clear();
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        keep_half_written(&self.now.place.name, "", cx);
        cx.notify();
    }

    /// Says that a message is written again, and what happens to the rest.
    fn editing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Editing { changes, undo } = self.now.editing?;
        let style = cx.style();
        let c = &style.colors;
        let set_undo = cx.listener(|_, on: &bool, _, cx| cx.emit(Said::UndoSince(*on)));
        let undo = (changes > 0).then(|| {
            let words = format!("Undo {}", many(changes, "change", "changes"));
            CheckBox::new("undo-since", words, undo, move |on, window, cx| set_undo(&on, window, cx))
        });
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_caption(&style).text_color(c.accent_text).child("Edit message"))
            .child(div().text_caption(&style).text_color(c.text_secondary).child("Everything after it is replaced"));
        let strip = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .pt(px(8.))
            .pl(px(14.))
            .pr(px(6.))
            .child(Icon::Edit.size(px(16.)).flex_none().text_color(c.accent_text))
            .child(div().flex_none().w(px(2.)).h(px(32.)).rounded_full().bg(c.accent))
            .child(words)
            .children(undo)
            .child(
                Button::icon_only("leave-message", Icon::Close, "Cancel")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Said::LeaveMessage))),
            );
        Some(strip.into_any_element())
    }

    /// Puts back what did not get to the hub, so that nobody has to write it again.
    pub fn give_back(&mut self, content: Vec<Content>, window: &mut Window, cx: &mut Context<Self>) {
        for one in content {
            match one {
                Content::Text { text } => {
                    let text = before(text, &self.text.read(cx).value());
                    // The field only says so itself when somebody types.
                    keep_half_written(&self.now.place.name, text.clone(), cx);
                    self.text.update(cx, |field, cx| go_on_with(text, field, window, cx));
                }
                other => self.attached.extend(Attached::again(other)),
            }
        }
        cx.notify();
    }

    /// The same for a place that is not in view.
    pub fn give_back_at(&mut self, place: &SharedString, content: Vec<Content>, cx: &mut Context<Self>) {
        for one in content {
            match one {
                Content::Text { text } => {
                    let since = half_written(place, cx).unwrap_or_default();
                    keep_half_written(place, before(text, &since), cx);
                }
                other => self.aside.entry(place.clone()).or_default().extend(Attached::again(other)),
            }
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.focus(window, cx));
    }

    /// Whoever types a letter somewhere else goes on in the field.
    pub fn type_in(&self, typed: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            text.focus(window, cx);
            text.insert(typed, window, cx);
        });
    }

    /// The folder that the AI works in.
    fn workplace(&self, cx: &mut Context<Self>) -> Option<Workplace> {
        self.now.computer.as_ref().map(|computer| Workplace::of(computer, cx))
    }

    /// Whether files go into the folder instead of along with the message. The one that a chat has got for itself is for what
    /// the AI makes.
    fn takes_files(&self) -> bool {
        self.now.computer.as_ref().is_some_and(|computer| !computer.is_own)
    }

    /// A draft is kept as plain text, so whoever comes back to it has its files looked up again.
    fn look_up_mentions(&mut self, cx: &mut Context<Self>) {
        let place = self.workplace(cx).map(|workplace| (self.now.place.name.clone(), workplace));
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
        let range = typed(&value, text.cursor()).filter(|range| is_new(range.start));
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
                (find(&files, &words, mention::MOST), files)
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
        attached.iter().filter_map(Attached::new_file).for_each(|file| find_place(file, cx));
        let attached: Vec<_> = attached.iter().filter_map(Attached::content).collect();
        let words = (!words.is_empty()).then_some(Content::Text { text: words });
        cx.emit(Said::Send(attached.into_iter().chain(words).collect()));
        self.text.update(cx, |text, cx| text.set_value("", window, cx));
        keep_half_written(&self.now.place.name, "", cx);
        cx.notify();
    }

    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut found = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let Some(name) = attached::name_of_pasted(image) else { continue };
                    self.add_pasted(name, image.clone(), window, cx);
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

    fn choose_photos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let take = move |files: &DraggedFiles, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.add_known(files, window, cx));
        };
        choose_to_attach(take, window, cx);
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
        let found = online(cx, attached::read(paths));
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| found.into_iter().for_each(|one| this.add(one, window, cx)));
        })
        .detach();
    }

    fn add_pasted(&mut self, name: String, image: Image, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        let pasted = online(cx, attached::pasted(name, image));
        cx.spawn_in(window, async move |this, cx| {
            let pasted = pasted.await;
            this.update_in(cx, |this, window, cx| match pasted {
                Ok(found) => this.add(found, window, cx),
                Err(error) => {
                    this.trouble = Some(format!("Couldn't paste the picture. {error}").into());
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn add(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        match found {
            Found::Picture(picture) => self.attached.push(Attached::Picture(picture)),
            Found::File(path) => self.upload(path, window, cx),
        }
        cx.notify();
    }

    fn upload(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let file = AttachedFile::on_its_way(&path);
        let (key, name) = (file.key, file.name.clone());
        self.attached.push(Attached::File(file));
        let session = Account::session(cx);
        cx.ask_in(window, async move { session.attach_file(&path).await }, move |this, answer, window, cx| {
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
                let (pictures, files): (Vec<_>, Vec<_>) = known.partition(|file| is_picture(&file.name, file.size));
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

    /// Words that somebody goes on with.
    pub fn begin_with(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let words = words.to_owned();
        self.text.update(cx, |text, cx| text.set_value(words, window, cx));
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
        let packed = online(cx, async move {
            if is_here {
                return Ok(Ask::BringIn { folder, file: file.to_string_lossy().into_owned() });
            }
            match hub_disk::size(&file).await {
                Ok(size) if size > LARGEST_FILE => Err("It's larger than 16 MB.".into()),
                _ => match hub_disk::read(&file).await {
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
    fn more_menu(&self, cx: &mut Context<Self>) -> Menu {
        enum More {
            Attach(AttachFrom),
            Mention,
            Work(Where),
            AlsoWork(Where),
        }
        let mut options = Vec::from(AttachFrom::ALL.map(|from| (from.choice(), More::Attach(from))));
        if self.now.computer.is_some() {
            options.push((Picked::from("Mention a file").icon(Icon::Named("at")).note("Or type @"), More::Mention));
        }
        let name = if self.now.helper.is_some() {
            "Add photos and files"
        } else if self.takes_files() {
            // The AI goes there itself when that is better. Somebody can also decide it, and in which folder.
            let there: Vec<_> = self.places().map(|place| place.device_id).collect();
            let others = hands::folders_to_pick("Also work in a folder", &there, cx);
            options.extend(others.into_iter().map(|(option, place)| (option, More::AlsoWork(place))));
            "Add photos, files or a computer"
        } else {
            let places = hands::folders_to_pick("Work in a folder", &[], cx);
            options.extend(places.into_iter().map(|(option, place)| (option, More::Work(place))));
            "Add photos, files or a folder"
        };
        let (options, picks): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let this = cx.weak_entity();
        let trigger = Button::icon_only("more", Icon::Add, name);
        menu("more", trigger, Anchor::BottomLeft, options, move |index, window, cx| {
            let work = match picks.get(index) {
                Some(More::Work(place)) => Some(Said::WorkIn(place.clone())),
                Some(More::AlsoWork(place)) => Some(Said::AlsoWorkIn(place.clone())),
                _ => None,
            };
            if let Some(said) = work {
                let _ = this.update(cx, |_, cx| cx.emit(said));
                return;
            }
            let pick = match picks.get(index) {
                Some(More::Attach(from)) => Some(*from),
                _ => None,
            };
            // The menu gives the focus back to its button when it closes, and people want to write now.
            let this = this.clone();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.focus(window, cx);
                    match pick {
                        Some(AttachFrom::Photos) => this.choose_photos(window, cx),
                        Some(AttachFrom::ThisComputer) => this.choose_files(window, cx),
                        None => this.begin_mention(window, cx),
                    }
                });
            });
        })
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
                .reachable(cx)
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
                        .hover(|this| this.bg(gpui_kit::black().opacity(0.8)))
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

    /// The main one first.
    fn places(&self) -> impl Iterator<Item = &Computer> {
        self.now.computer.iter().chain(&self.now.also_on)
    }

    /// The ones to show over the field. Those of a helper stand beside its name.
    fn places_to_show(&self) -> impl Iterator<Item = &Computer> {
        self.places().filter(|_| self.now.helper.is_none())
    }

    /// Says where the AI works, for as long as it may.
    fn place(&self, at: usize, computer: &Computer, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_here = hands::is_here(computer, cx);
        // Nobody has chosen the folder of a chat, so what counts is the computer.
        let is_the_hub = computer.device_id == THE_HUB;
        let (icon, words, note) = match computer.is_own {
            true => (if is_the_hub { Icon::Home } else { Icon::Laptop }, hands::name_of(computer, cx), None),
            false => (Icon::Folder, name(&computer.folder), Some(hands::on_which(computer, cx))),
        };
        let place = match computer.is_own {
            // Where exactly is nothing that anybody could open.
            true if is_the_hub => "Files from this chat are on the hub".to_owned(),
            true => format!("Files from this chat are in {}", computer.folder),
            false => format!("The assistant works in {}", computer.folder),
        };
        let is_off = !hands::is_on(computer.device_id, cx);
        let hint = match is_off {
            true => hands::what_helps(computer.device_id, cx).into(),
            false => SharedString::from(place),
        };
        let off = is_off.then(|| div().flex_none().text_color(c.waiting_text).child(hands::OFF));
        let shown = computer.clone();
        div()
            .id(("place", at))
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

    /// How much the AI may do in one of its places without a question, and the way out of those that aren't the main one.
    /// That computer decides, so it has to be on.
    fn freedom(&self, at: usize, computer: &Computer, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let has_sandbox = hands::has_sandbox(computer.device_id, cx);
        let (words, _) = freedom_in_words(computer.freedom, has_sandbox);
        let mut options = Vec::new();
        if hands::is_on(computer.device_id, cx) {
            options.extend(FREEDOMS.into_iter().enumerate().map(|(at, freedom)| {
                let (name, note) = freedom_in_words(freedom, has_sandbox);
                let one = Picked::from(name).icon(icon(freedom)).note(note).chosen(freedom == computer.freedom);
                let one = if at == 0 { one.heading("What the assistant can do without asking") } else { one };
                (one, Said::Freely(computer.clone(), freedom))
            }));
            if at > 0 {
                let other = Picked::from("Use another folder").icon(Icon::Folder).divided();
                options.push((other, Said::AlsoWorkIn(Where::Existing(computer.device_id))));
            }
        }
        if at > 0 {
            let leave = format!("Stop using {}", hands::name_in_text(computer, cx));
            options.push((Picked::from(leave).icon(Icon::Close), Said::Leave(computer.clone())));
        }
        if options.is_empty() {
            let words = div().pl(px(6.)).text_caption(&style).text_color(style.colors.text_secondary).child(words);
            return words.into_any_element();
        }
        let (options, picks): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let this = cx.weak_entity();
        let trigger =
            Button::new(("freedom", at), words).icon(icon(computer.freedom)).kind(Kind::Subtle).small().opens_menu();
        menu(("freedom-menu", at), trigger, Anchor::BottomLeft, options, move |index, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(picks[index].clone()));
        })
        .into_any_element()
    }

    fn button(&self, is_empty: bool, there: f32, cx: &mut Context<Self>) -> SendButton {
        let sends = match is_empty {
            true if self.now.is_working => Sends::Stop,
            true => Sends::Nothing,
            false => Sends::Message,
        };
        let click = cx.listener(
            move |this, _, window, cx| {
                if sends == Sends::Stop { cx.emit(Said::Stop) } else { this.send(window, cx) }
            },
        );
        SendButton::new(sends, click).there(there)
    }
}

/// It went out with a message, so it is worth keeping.
fn find_place(file: Uuid, cx: &mut gpui_kit::App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.attached_file_was_sent(file).await });
    cx.spawn(async move |_| {
        // Then it stays with the letters, where people can move it themselves.
        let _ = answer.await;
    })
    .detach();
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
fn icon(freedom: Freedom) -> Icon {
    match freedom {
        Freedom::Look => Icon::Eye,
        Freedom::Ask => Icon::Shield,
        Freedom::Files => Icon::Edit,
        Freedom::Everything => Icon::Laptop,
    }
}

impl Composer {
    /// Where a new chat begins, a light goes around the field once and stays there faintly.
    fn light(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        const GOES_AROUND: Duration = Duration::from_millis(1900);
        /// How long it takes until it's the brightest, as a part of that, and how much of it stays.
        const RISES: f32 = 0.3;
        const STAYS: f32 = 0.55;
        let is_new = if self.now.place.is.is_none() { 1.0_f32 } else { 0. };
        let light = transition("light", is_new, USUAL.transition(), window, cx);
        let is_still = cx.reduce_motion();
        (light > 0.).then(|| {
            let whole = div().absolute().inset_0();
            whole.with_animation("goes-around", Animation::new(GOES_AROUND), move |this, t| {
                let t = if is_still { 1. } else { t };
                let bright = match t < RISES {
                    true => ease(t / RISES),
                    false => mix(1., STAYS, (t - RISES) / (1. - RISES)),
                };
                this.child(halo(RADIUS, light * bright, ease(t) * 0.7))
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
        let bare = transition("bare", if self.now.is_bare { 1.0_f32 } else { 0. }, USUAL.transition(), window, cx);
        let hint: SharedString = match (self.now.is_answering, &self.now.helper, self.now.is_working) {
            (true, ..) => "Your answer".into(),
            (_, Some(name), _) => format!("Message “{name}”").into(),
            (.., true) => "Send a follow-up".into(),
            _ => self.now.invites.clone(),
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
                .child("Saved to your private files, in the folder “Paperwork” until it's organized")
        });
        let more = self.more_menu(cx);
        // It stands where people look for who listens.
        let icon = self.icon.map(|doing| {
            let (mood, letters) = mood(listening(doing, self.written(cx)));
            let icon = HomeAssistant::face("icon", px(26.), cx).mood(mood).letters(letters);
            div().flex().flex_none().items_center().h(writing_height(&style)).pl(px(8.)).child(icon)
        });
        let places = self.places_to_show().enumerate().map(|(at, computer)| {
            let both = div().flex().items_center().max_w_full().gap(px(4.));
            // On the hub there is nothing to choose, because nothing there gets out of its sandbox.
            let freedom = (computer.device_id != THE_HUB).then(|| self.freedom(at, computer, cx));
            both.child(self.place(at, computer, cx)).children(freedom)
        });
        let places: Vec<_> = places.collect();
        let places = (!places.is_empty())
            .then(|| div().flex().flex_wrap().items_center().gap(px(4.)).pt(px(6.)).px(px(8.)).children(places));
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

        let line = writing_line(text, &style).pl(px(if icon.is_some() { 9. } else { 14. })).pr(px(14.));

        let there = 1. - bare;
        let field = writing_field(there, cx)
            .id("composer")
            .children(self.light(window, cx))
            .gap(px(10.))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.drop_in(paths.paths(), window, cx)))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(dropped))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| this.add_known(files, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.step(-1, cx);
                if this.written(cx) == 0 {
                    window.dispatch_action(Box::new(ToMessages), cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| this.take_offer(window, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.take_offer(window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if let Some(start) = this.offers(cx).map(|mention| mention.range.start) {
                    (this.mention, this.left_alone) = (None, Some(start));
                    // It closes only that, and not the window as well.
                    cx.stop_propagation();
                } else if this.now.editing.is_some() {
                    cx.emit(Said::LeaveMessage);
                    cx.stop_propagation();
                }
            }))
            .children(self.mention.as_ref().and_then(|mention| mention.list(top, cx)))
            .child(smooth("editing").in_gap(px(10.)).children(self.editing(cx)))
            .child(smooth("place").in_gap(px(10.)).children(places))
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
            .child(div().flex().items_end().children(icon).child(line));
        writing_bar(writing_tool(more, there, cx), (&self.text, field), self.button(is_empty, there, cx))
            .max_w(px(WIDEST))
    }
}
