//! A text in a window of its own: Markdown laid out for reading, and notes, code and settings as they are. What is on the
//! hub can be changed there. It is saved without a button, and what others change in the meantime comes in between.

mod merge;
mod raw;

use std::{ops::Range, path::PathBuf, time::Duration};

use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::text::{TaskToggleEvent, TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardItem, Context, Entity, KeyDownEvent, Pixels, SharedString, StyleRefinement,
    Subscription, Task, Window, div, px, relative,
};
use hub_app::{Account, InTab, Thing, failure, on_change, online, online_at_quit, open, show, words::ago};
use hub_client::{
    Error, Session,
    protocol::{Bytes, File},
};
use hub_elements_ui::{look, ready, with_figures};
use hub_ui::{
    ActiveStyle, Button, Icon, Notice, Picked, StyledText, Tone, Toolbar, is_markdown, menu, page_width, progress_ring,
    screen, smooth,
};
use uuid::Uuid;

use crate::{files::show_in_folder, pictures::open_elsewhere};
use merge::{difference, merge, moved};
use raw::Form;

/// What the keys of these windows begin with. The rest is the id of the file.
pub const TEXT: &str = "text";
/// The same for texts that are not among the files, such as those that came with a mail.
const SENT: &str = "text-sent";

const SIZE: (f32, f32) = (820., 760.);
/// Longer Markdown is shown as it is written.
const LONGEST_LAID_OUT: usize = 512 << 10;
/// How long somebody stops writing before it is saved.
const PAUSE: Duration = Duration::from_millis(800);
/// How long to wait before the next try when it could not be saved.
const AGAIN: Duration = Duration::from_secs(10);

/// The text of a file on the hub, by the id of the file.
pub fn thing(file: Uuid) -> Thing {
    thing_of(TEXT, file, "Text".into(), From::Hub)
}

/// Shows a text that is only on this computer.
pub fn show_sent(id: Uuid, name: &str, path: PathBuf, cx: &mut App) {
    show(thing_of(SENT, id, name.to_owned().into(), From::Path(path)), cx);
}

pub fn show_text(file: &File, cx: &mut App) {
    show(thing_of(TEXT, file.id, file.title().to_owned().into(), From::Hub), cx);
}

fn thing_of(kind: &str, id: Uuid, name: SharedString, from: From) -> Thing {
    Thing::new(format!("{kind}:{id}"), name.clone(), Icon::Notes, SIZE, move |_, cx| {
        cx.new(|cx| Reader::new(id, name.clone(), from.clone(), cx))
    })
}

#[derive(Clone)]
enum From {
    Hub,
    Path(PathBuf),
}

/// What the hub holds, as far as this window knows.
#[derive(Clone)]
struct There {
    text: String,
    form: Form,
    /// BLAKE3 of the file.
    mark: Bytes,
}

impl There {
    fn of(content: &[u8]) -> Option<Self> {
        let (text, form) = raw::read(content)?;
        Some(Self { text, form, mark: mark_of(content) })
    }
}

fn mark_of(content: &[u8]) -> Bytes {
    blake3::hash(content).as_bytes().to_vec().into()
}

#[derive(Default)]
enum State {
    #[default]
    Loading,
    Here(There),
    /// It cannot be shown, and why.
    Not(SharedString),
}

pub struct Reader {
    id: Uuid,
    name: SharedString,
    from: From,
    file: Option<File>,
    state: State,
    /// What is in the window. More than what the hub holds while somebody writes.
    text: String,
    /// Whether the views below still show something else.
    is_new: bool,
    laid_out: Option<Entity<TextViewState>>,
    /// With the colors of a language.
    editor: Option<(Entity<EditorState>, Option<String>, Subscription)>,
    is_editing: bool,
    is_saving: bool,
    is_loading: bool,
    /// The hub said that something changed while it was asked already.
    is_outdated: bool,
    is_copied: bool,
    trouble: Option<SharedString>,
    /// How wide it is as a part of a page. In a window of its own it's as wide as that.
    within: Option<Pixels>,
    /// Saves after a pause.
    waits: Option<Task<()>>,
    session: Session,
    _quits: Subscription,
}

impl Reader {
    /// Only the text, for a look into a file. It's as wide as somebody says with [`Reader::fit`].
    pub fn glance(file: &File, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(file.id, file.title().to_owned().into(), From::Hub, cx);
        this.within = Some(px(0.));
        this
    }

    pub fn fit(&mut self, width: Pixels) {
        self.within = Some(width);
    }

    fn new(id: Uuid, name: SharedString, from: From, cx: &mut Context<Self>) -> Self {
        let quits = cx.on_app_quit(|this, cx| {
            let saved = this.unsaved().filter(|_| !this.is_saving).map(|(file, there)| {
                let (session, text) = (this.session.clone(), this.text.clone());
                online_at_quit(cx, async move { _ = keep(&session, file, there, text).await })
            });
            async move {
                if let Some(saved) = saved {
                    saved.await;
                }
            }
        });
        let mut this = Self {
            id,
            name,
            from,
            file: None,
            state: State::Loading,
            text: String::new(),
            is_new: false,
            laid_out: None,
            editor: None,
            is_editing: false,
            is_saving: false,
            is_loading: false,
            is_outdated: false,
            is_copied: false,
            trouble: None,
            within: None,
            waits: None,
            session: Account::session(cx),
            _quits: quits,
        };
        match &this.from {
            From::Hub => {
                on_change(cx, &["files"], |this: &mut Self, cx| this.load(cx));
                this.load(cx);
            }
            From::Path(path) => this.read(path.clone(), cx),
        }
        this
    }

    fn read(&self, path: PathBuf, cx: &mut Context<Self>) {
        let read = cx.background_spawn(async move {
            let is_long = std::fs::metadata(&path)?.len() > open::LONGEST_TEXT;
            Ok::<_, std::io::Error>(if is_long { None } else { Some(std::fs::read(&path)?) })
        });
        cx.spawn(async move |this, cx| {
            let content = read.await;
            this.update(cx, |this, cx| match content {
                Ok(Some(content)) => this.arrived(There::of(&content), cx),
                Ok(None) => this.give_up(TOO_LONG, cx),
                Err(error) => this.fail(&error.into(), cx),
            })
        })
        .detach();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.is_loading || self.is_saving {
            self.is_outdated = true;
            return;
        }
        (self.is_loading, self.is_outdated) = (true, false);
        let known = self.file.clone().filter(|_| matches!(self.state, State::Here(_)));
        let (session, id) = (self.session.clone(), self.id);
        let answer = online(cx, async move { fetch(&session, id, known.as_ref()).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_loading = false;
                // What was saved in the meantime is newer than the answer.
                if this.is_saving || this.is_outdated {
                    this.is_outdated = true;
                    return this.load(cx);
                }
                match answer {
                    Ok(Fetched::Same(file)) => this.file = Some(file),
                    Ok(Fetched::New(file, there)) => {
                        this.file = Some(file);
                        this.arrived(there, cx);
                    }
                    Ok(Fetched::TooLong) => this.give_up(TOO_LONG, cx),
                    Ok(Fetched::Gone) => this.give_up("This file was deleted or is no longer shared with you.", cx),
                    Err(error) => this.fail(&error, cx),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn arrived(&mut self, there: Option<There>, cx: &mut Context<Self>) {
        let Some(there) = there else { return self.give_up("This file isn't text.", cx) };
        let before = match &self.state {
            State::Here(before) => before.text.clone(),
            _ => {
                // Nothing to read yet, so somebody wants to write.
                self.is_editing = there.text.trim().is_empty() && self.can_edit();
                self.text.clone()
            }
        };
        let text = merge(&before, &self.text, &there.text);
        self.is_new |= text != self.text || matches!(self.state, State::Loading | State::Not(_));
        (self.text, self.state) = (text, State::Here(there));
        if self.unsaved().is_some() {
            self.save(cx);
        }
        cx.notify();
    }

    fn give_up(&mut self, why: &'static str, cx: &mut Context<Self>) {
        (self.state, self.is_editing) = (State::Not(why.into()), false);
        cx.notify();
    }

    fn fail(&mut self, error: &Error, cx: &mut Context<Self>) {
        let words = failure(error, cx);
        // Something to read is better than a reason why there is nothing newer.
        if !matches!(self.state, State::Here(_)) {
            self.state = State::Not(words);
        }
        cx.notify();
    }

    fn can_edit(&self) -> bool {
        let is_open = |file: &File| file.home.as_ref().is_none_or(|home| home.can_edit);
        self.file.as_ref().is_some_and(|file| file.within.is_none() && is_open(file))
    }

    /// The file, and what the hub holds of it, if there is something else in the window.
    fn unsaved(&self) -> Option<(File, There)> {
        match (&self.file, &self.state) {
            (Some(file), State::Here(there)) if there.text != self.text => Some((file.clone(), there.clone())),
            _ => None,
        }
    }

    /// The window can be closed before that. This stays until everything is on the hub.
    fn save_soon(&mut self, after: Duration, cx: &mut Context<Self>) {
        let this = cx.entity();
        self.waits = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| this.save(cx));
        }));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some((file, there)) = self.unsaved().filter(|_| !self.is_saving) else { return };
        self.is_saving = true;
        let (session, sent) = (self.session.clone(), self.text.clone());
        let saved = online(cx, {
            let sent = sent.clone();
            async move { keep(&session, file, there, sent).await }
        });
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let saved = saved.await;
            this.update(cx, |this, cx| {
                this.is_saving = false;
                match saved {
                    Ok((file, there)) => {
                        let text = merge(&sent, &this.text, &there.text);
                        this.is_new |= text != this.text;
                        (this.text, this.file, this.trouble) = (text, Some(file), None);
                        this.state = State::Here(there);
                        this.save(cx);
                    }
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        if matches!(error, Error::Unreachable) {
                            this.save_soon(AGAIN, cx);
                        }
                    }
                }
                if this.is_outdated {
                    this.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_editing = !self.is_editing;
        if !self.is_editing {
            // What was written has to be laid out.
            self.is_new = true;
            self.save(cx);
        } else if let Some((editor, ..)) = &self.editor {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn tick(&mut self, event: &TaskToggleEvent, cx: &mut Context<Self>) {
        let Some(at) = same_box(&self.text, &ready(&self.text), event.marker_range()) else { return };
        self.text.replace_range(at, if event.checked() { "[x]" } else { "[ ]" });
        self.is_new = true;
        self.save(cx);
        cx.notify();
    }

    fn open_elsewhere(&mut self, cx: &mut Context<Self>) {
        let opened = match (&self.from, &self.file) {
            (From::Path(path), _) => return cx.open_with_system(path),
            (From::Hub, Some(file)) => open_elsewhere(file, cx),
            _ => return,
        };
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.trouble = opened.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    fn is_laid_out(&self) -> bool {
        is_markdown(&self.name) && self.text.len() <= LONGEST_LAID_OUT
    }

    /// Gives the views what is new, without moving anything that somebody looks at.
    fn bring_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_laid_out() {
            let text = ready(&self.text);
            match &self.laid_out {
                Some(there) => there.update(cx, |there, cx| there.set_text(&text, cx)),
                None => self.laid_out = Some(cx.new(|cx| TextViewState::markdown(&text, cx))),
            }
        }
        let language = language_of(&self.name).map(str::to_owned);
        self.editor.take_if(|(_, old, _)| *old != language);
        let (editor, ..) = self.editor.get_or_insert_with(|| {
            let editor = cx.new(|cx| {
                let editor = EditorState::new(window, cx).soft_wrap(true).default_value(self.text.clone());
                let is_code = language.is_some() && !is_markdown(&self.name);
                editor.line_number(is_code).language(language.clone().unwrap_or_default())
            });
            let written = cx.subscribe(&editor, |this, editor, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.is_editing {
                    this.text = editor.read(cx).value().to_string();
                    this.save_soon(PAUSE, cx);
                }
            });
            if self.is_editing {
                editor.update(cx, |editor, cx| editor.focus(window, cx));
            }
            (editor, language, written)
        });
        editor.update(cx, |editor, cx| {
            let (gone, new) = difference(&editor.value(), &self.text);
            if gone.is_empty() && new.is_empty() {
                return;
            }
            let chosen = editor.selected_range();
            let place = |at| moved(at, &gone, new.len());
            let after = place(chosen.start)..place(chosen.end);
            editor.set_selected_range(gone.clone(), cx);
            editor.replace(new.to_owned(), window, cx);
            editor.set_selected_range(after, cx);
        });
    }

    fn bar(&self, cx: &Context<Self>) -> Toolbar {
        let is_here = matches!(self.state, State::Here(_));
        let detail = match &self.file {
            _ if self.is_saving || self.unsaved().is_some() => "Saving…".to_owned(),
            Some(_) if self.is_editing => "Saved".to_owned(),
            Some(file) => format!("Edited {}", ago(file.taken_at)),
            None => String::new(),
        };
        let (words, icon) = if self.is_editing { ("Done", Icon::Check) } else { ("Edit", Icon::Edit) };
        let edit = (is_here && self.can_edit()).then(|| {
            Button::new("edit", words).icon(icon).on_click(cx.listener(|this, _, window, cx| this.edit(window, cx)))
        });
        let copied = if self.is_copied { ("Copied", Icon::Check) } else { ("Copy all", Icon::Copy) };
        let copy = is_here.then(|| {
            Button::icon_only("copy", copied.1, copied.0).on_click(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.text.clone()));
                this.is_copied = true;
                cx.notify();
            }))
        });
        type Deed = fn(&mut Reader, &mut Context<Reader>);
        let mut deeds: Vec<(Picked, Deed)> = Vec::new();
        if !open::is_program(&self.name) {
            deeds.push((Picked::from("Open in another app").icon(Icon::Apart), |this, cx| this.open_elsewhere(cx)));
        }
        if self.file.is_some() {
            deeds.push((Picked::from("Show in folder").icon(Icon::Folder), |this, cx| {
                if let Some(file) = &this.file {
                    show_in_folder(file, cx);
                }
            }));
        }
        let more = (!deeds.is_empty()).then(|| {
            let (options, deeds): (Vec<_>, Vec<_>) = deeds.into_iter().unzip();
            let this = cx.weak_entity();
            let button = Button::icon_only("more", Icon::More, "More");
            menu("more-menu", button, Anchor::TopRight, options, move |index, _, cx| {
                let _ = this.update(cx, |this, cx| deeds[index](this, cx));
            })
        });
        let tools = [edit.map(IntoElement::into_any_element), copy.map(IntoElement::into_any_element)];
        let tools = tools.into_iter().flatten().chain(more.map(IntoElement::into_any_element));
        tools.fold(Toolbar::new(self.name.clone()).detail(detail), Toolbar::right)
    }

    fn body(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let width = self.within.unwrap_or_else(|| page_width(window, cx));
        let beside = ((width - style.metrics.measure) / 2.).max(px(28.));
        match &self.state {
            State::Loading => {
                let ring = progress_ring("loading", px(28.), cx);
                div().size_full().flex().justify_center().pt(px(80.)).child(ring).into_any_element()
            }
            State::Not(why) => div()
                .size_full()
                .pt(px(80.))
                .px(px(28.))
                .text_center()
                .text_body(&style)
                .text_color(c.text_secondary)
                .child(why.clone())
                .into_any_element(),
            State::Here(_) => match self.laid_out.as_ref().filter(|_| self.is_laid_out() && !self.is_editing) {
                Some(laid_out) => {
                    let text = with_figures(TextView::new(laid_out))
                        .selectable(true)
                        .scrollable(true)
                        .style(look::markdown(&style, cx))
                        .text_reading(&style)
                        .list_style(StyleRefinement::default().text_color(c.text_secondary))
                        .pt(px(18.))
                        .px(beside);
                    let this = cx.weak_entity();
                    let text = match self.can_edit() {
                        true => text.on_task_toggle(move |event, _, cx| {
                            let _ = this.update(cx, |this, cx| this.tick(event, cx));
                        }),
                        false => text,
                    };
                    div().size_full().child(text).into_any_element()
                }
                None => {
                    let is_code = language_of(&self.name).is_some() && !is_markdown(&self.name);
                    let editor = self.editor.as_ref().map(|(editor, ..)| {
                        Editor::new(editor)
                            .readonly(!self.is_editing)
                            .appearance(false)
                            .bordered(false)
                            .h(relative(1.))
                            .text_code(&style)
                    });
                    let beside = if is_code { px(8.) } else { beside - px(12.) };
                    div().size_full().px(beside).pt(px(8.)).children(editor).into_any_element()
                }
            },
        }
    }
}

const TOO_LONG: &str = "This file is too large to show here.";

enum Fetched {
    /// Only something about the file may be different, such as its name.
    Same(File),
    /// Without a text if it is something else.
    New(File, Option<There>),
    TooLong,
    Gone,
}

async fn fetch(session: &Session, id: Uuid, known: Option<&File>) -> Result<Fetched, Error> {
    let file = match session.file(id).await {
        Ok(file) if file.trashed_at.is_none() => file,
        Ok(_) => return Ok(Fetched::Gone),
        Err(error) if error.is_not_found() => return Ok(Fetched::Gone),
        Err(error) => return Err(error),
    };
    if known.is_some_and(|known| (known.size, known.taken_at) == (file.size, file.taken_at)) {
        return Ok(Fetched::Same(file));
    }
    if file.size > open::LONGEST_TEXT {
        return Ok(Fetched::TooLong);
    }
    let content = session.content(id, 0..file.size).await?;
    Ok(Fetched::New(file, There::of(&content)))
}

/// Saves a text that somebody made out of what was `there`. If others changed that in the meantime, both are in what is
/// saved.
async fn keep(session: &Session, file: File, mut there: There, mut text: String) -> Result<(File, There), Error> {
    const TRIES: usize = 5;
    let mut tries = 0;
    loop {
        let content = raw::written(&text, there.form);
        let mark = mark_of(&content);
        tries += 1;
        match session.replace_content(&file, there.mark.clone(), content).await {
            Ok(file) => return Ok((file, There { text, mark, form: there.form })),
            Err(error) if error.is_conflict() && tries < TRIES => {
                let Fetched::New(_, Some(now)) = fetch(session, file.id, None).await? else { return Err(error) };
                text = merge(&there.text, &text, &now.text);
                there = now;
            }
            Err(error) => return Err(error),
        }
    }
}

/// The name that colors go by. Nothing for plain words.
fn language_of(name: &str) -> Option<&str> {
    let name = name.trim_end_matches(['.', ' ']);
    let ending = name.rsplit('.').next().unwrap_or(name);
    let is_plain = ["txt", "text", "log", "srt", "vtt"].iter().any(|plain| ending.eq_ignore_ascii_case(plain));
    let is_document = !name.contains('.') && !["makefile", "dockerfile", "justfile"].contains(&&*name.to_lowercase());
    (!is_plain && !is_document).then_some(ending)
}

/// Where the box to tick is in a text that was drawn a little differently.
fn same_box(text: &str, drawn: &str, at: Range<usize>) -> Option<Range<usize>> {
    let boxes = |text: &str| -> Vec<usize> {
        let mut all: Vec<usize> =
            ["[ ]", "[x]", "[X]"].iter().flat_map(|one| text.match_indices(one)).map(|it| it.0).collect();
        all.sort_unstable();
        all
    };
    let index = boxes(drawn).binary_search(&at.start).ok()?;
    boxes(text).get(index).map(|start| *start..*start + 3)
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(file) = &self.file
            && *self.name != *file.title()
        {
            self.name = file.title().to_owned().into();
            self.is_new = true;
        }
        if std::mem::take(&mut self.is_new) {
            if self.within.is_none() {
                let kind = if matches!(self.from, From::Hub) { TEXT } else { SENT };
                let key = format!("{kind}:{}", self.id);
                InTab::here(window, cx).shows(key, self.name.clone(), Icon::Notes, window, cx);
            }
            self.is_copied = false;
            self.bring_in(window, cx);
        }
        if self.within.is_some() {
            return self.body(window, cx);
        }
        let trouble = self.trouble.clone().map(|words| {
            let title = if self.unsaved().is_some() { "Couldn't save your changes" } else { "Something went wrong" };
            div().px(px(16.)).pt(px(10.)).child(Notice::new(Tone::Critical, title).text(words))
        });
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                // It is saved anyway, but the fingers of many people do this.
                if event.keystroke.modifiers.secondary(cx) && event.keystroke.key == "s" {
                    this.save(cx);
                }
            }))
            .child(smooth("trouble").children(trouble))
            .child(div().flex_1().min_h_0().w_full().child(self.body(window, cx)));
        screen(self.bar(cx), body, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_found_again() {
        let text = "Cost \\(5\\)\n- [ ] Tent\n- [x] Map";
        let drawn = "Cost $5$\n- [ ] Tent\n- [x] Map";
        let at = drawn.find("[x]").unwrap();
        let found = same_box(text, drawn, at..at + 3).unwrap();
        assert_eq!(&text[found.clone()], "[x]");
        assert_eq!(found.start, text.find("[x]").unwrap());
        assert_eq!(same_box("no list", drawn, at..at + 3), None);
    }

    #[test]
    fn code_has_a_language() {
        let names = ["a.rs", "Notes.TXT", "README", "Makefile", "list.md", "x.json"].map(language_of);
        assert_eq!(names, [Some("rs"), None, None, Some("Makefile"), Some("md"), Some("json")]);
    }
}
