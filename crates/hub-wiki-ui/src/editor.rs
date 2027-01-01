//! Writes a whole page: its name, where it stands, and its text as Markdown.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, ExternalPaths, Focusable, SharedString, Subscription, Task, Window,
    div, px,
};
use hub_app::{AccessChip, Account, AskHub, DraggedFiles, Loaded, can_undo, failure, seen_by_means, visible_to};
use hub_client::{
    Session,
    protocol::{
        Audience,
        ai::AiStatus,
        search::Named,
        wiki::{AppliesTo, SaveWikiPage, WikiFileCopy, WikiPage, WikiSource},
    },
};
use hub_ui::{
    ActiveStyle, AskName, Button, CARD_EDGE, Choice, Field, FormGroup, Icon, Kind, LongField, Notice, PAGE_EDGE,
    Picked, Reachable, Scrolls, StyledText, Sure, Tone, Toolbar, form_row, form_words, page_column, screen, smooth,
    switch,
};
use hub_views::{
    wiki::{
        tree::in_words,
        writing::{cited, whole},
    },
    wiki_sources::{again, title},
};
use uuid::Uuid;

use crate::{
    deeds::can_undo_change,
    guide::Told,
    pictures::{Writes, drop_files, drop_from_hub, paste, with_pictures},
    reading::SKILL_FILE,
    source,
};

/// What a page is called that has no name yet.
pub const NEW_PAGE: &str = "New page";

const ABOUT_THE_DESCRIPTION: &str = "Your assistant reads only the description until it needs the skill.";

pub enum EditorEvent {
    /// It is saved, and stands there now.
    Done(Audience, Uuid),
    Cancel,
}

impl EventEmitter<EditorEvent> for Editor {}

pub struct Editor {
    /// What the page was like when somebody began.
    before: SaveWikiPage,
    of: Audience,
    folder: String,
    /// Those of the family, and those of this person.
    folders: HashMap<Audience, Vec<String>>,
    name: Entity<InputState>,
    about: Entity<TextareaState>,
    text: Entity<TextareaState>,
    /// Those that are new in it.
    pictures: Vec<WikiFileCopy>,
    is_private: bool,
    sources: Vec<WikiSource>,
    is_busy: bool,
    trouble: Option<SharedString>,
    /// Whether there is an AI that can choose a folder.
    ai: Loaded<AiStatus>,
    _typing: [Subscription; 3],
}

/// What is to be written for these people, before there is anything.
pub fn nothing(of: Audience) -> SaveWikiPage {
    SaveWikiPage {
        of,
        id: None,
        folder: String::new(),
        name: String::new(),
        about: String::new(),
        always: false,
        applies_to: None,
        private: false,
        text: String::new(),
        version: 0,
        shown: Vec::new(),
        sources: Vec::new(),
    }
}

fn kind_of(page: &SaveWikiPage) -> Option<Told> {
    page.applies_to.as_ref().and_then(Told::by)
}

/// Goes on with something else, unless somebody still has to decide what happens to what they wrote in `editor`.
pub fn leave<V: 'static>(
    this: &mut V,
    editor: Option<Entity<Editor>>,
    then: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    if !editor.is_some_and(|editor| editor.read(cx).is_changed(cx)) {
        return then(this, window, cx);
    }
    let (this, there) = (cx.weak_entity(), window.window_handle());
    let leave = move |cx: &mut App| {
        let _ = there.update(cx, |_, window, cx| this.update(cx, |this, cx| then(this, window, cx)));
    };
    Sure::lose("Discard changes?", "Your changes haven't been saved.", "Discard", leave, window, cx);
}

impl Editor {
    pub fn of(
        page: &WikiPage,
        folders: HashMap<Audience, Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (page, sources) = whole(page);
        Self::new(page, sources, folders, window, cx)
    }

    /// A new skill, which the assistant uses by itself as soon as it's there.
    pub fn skill(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = SaveWikiPage { applies_to: Some(AppliesTo::WhenItFits), ..nothing(Audience::OF_NEW) };
        Self::new(page, Vec::new(), HashMap::new(), window, cx)
    }

    /// A new page.
    pub fn blank(
        of: Audience,
        folder: String,
        name: &str,
        folders: HashMap<Audience, Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let page = SaveWikiPage { folder, name: name.into(), ..nothing(of) };
        Self::new(page, Vec::new(), folders, window, cx)
    }

    fn new(
        page: SaveWikiPage,
        sources: Vec<WikiSource>,
        folders: HashMap<Audience, Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Add name").default_value(page.name.clone()));
        let kind = kind_of(&page);
        let about = cx.new(|cx| {
            let words = match kind {
                Some(Told::Skill) => "What it does and when to use it",
                _ => "One sentence about this page",
            };
            // It is one paragraph, so Enter does nothing in it.
            let about = TextareaState::new(window, cx).auto_grow(1, 12).submit_on_enter(true);
            about.placeholder(words).default_value(page.about.clone())
        });
        let text = cx.new(|cx| {
            let words = match kind {
                Some(Told::Skill) => "Write how to do it, step by step",
                Some(Told::Instructions) => "Write one instruction per line",
                None => "Write one fact per line",
            };
            TextareaState::new(window, cx).auto_grow(14, 2000).placeholder(words).default_value(page.text.clone())
        });
        if page.name.is_empty() {
            name.update(cx, |name, cx| name.focus(window, cx));
        } else {
            text.update(cx, |text, cx| text.focus(window, cx));
        }
        let typing = [
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&about, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&text, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        if page.id.is_none() {
            let ai = Account::session(cx).ai();
            Loaded::fetch(cx, |this: &mut Self| &mut this.ai, async move { ai.status().await });
        }
        Self {
            of: page.of,
            folder: page.folder.clone(),
            before: page,
            folders,
            name,
            about,
            text,
            pictures: Vec::new(),
            is_private: false,
            sources,
            is_busy: false,
            trouble: None,
            ai: Loaded::Loading,
            _typing: typing,
        }
    }

    fn now(&self, cx: &App) -> SaveWikiPage {
        SaveWikiPage {
            of: self.of,
            folder: self.folder.clone(),
            name: self.name.read(cx).value().trim().to_owned(),
            about: self.about.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" "),
            text: self.text.read(cx).value().to_string(),
            sources: self.sources.iter().map(|source| source.id).collect(),
            private: self.is_private && self.of == Audience::Private,
            ..self.before.clone()
        }
    }

    /// What it says to the assistant. Nothing for a page of the wiki.
    fn kind(&self) -> Option<Told> {
        kind_of(&self.before)
    }

    /// Whether it is a page that is not there yet.
    pub fn is_new(&self) -> bool {
        self.before.id.is_none()
    }

    pub fn is_changed(&self, cx: &App) -> bool {
        let now = self.now(cx);
        // Where a new page would stand is nothing that somebody would miss.
        let is_moved = self.before.id.is_some() && now.folder != self.before.folder;
        is_moved || now.name != self.before.name || now.about != self.before.about || now.text != self.before.text
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let (before, now) = (self.before.clone(), with_pictures(self.now(cx), self.pictures.clone()));
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        cx.ask(async move { session.save_wiki_page_with(&now).await }, |this, answer, cx| {
            this.is_busy = false;
            match answer {
                Ok(saved) => {
                    let (of, id) = (saved.page.card.of, saved.page.card.id);
                    let after = saved.page.unchanged();
                    match before.id {
                        Some(_) => can_undo_change(before, after, cx),
                        None => {
                            let back = async move |session: Session| session.remove_wiki_page(of, id).await;
                            can_undo(back, cx);
                        }
                    }
                    cx.emit(EditorEvent::Done(of, id));
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Puts the number of a source behind the line where somebody writes.
    fn insert(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            let value = text.value();
            let (place, note) = cited(&value, text.cursor(), at + 1);
            text.set_selected_range(place..place, cx);
            text.insert(note, window, cx);
            text.focus(window, cx);
        });
    }

    fn ask_source(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (this, here) = (cx.weak_entity(), window.window_handle());
        let then = move |source: WikiSource, cx: &mut App| {
            let this = this.clone();
            let _ = here.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    let known = this.sources.iter().position(|known| known.id == source.id);
                    let at = known.unwrap_or_else(|| {
                        this.sources.push(source);
                        this.sources.len() - 1
                    });
                    this.insert(at, window, cx);
                    cx.notify();
                })
            });
        };
        source::ask(self.of, then, window, cx);
    }

    /// Lets other people see the new page. They need to see its sources as well, and otherwise it stays as it was.
    fn show_to(&mut self, of: Audience, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.of, of);
        self.trouble = None;
        cx.notify();
        if self.sources.is_empty() || before == of {
            return;
        }
        self.is_busy = true;
        let (session, sources) = (Account::session(cx), self.sources.clone());
        cx.ask(
            async move {
                let mut there = Vec::with_capacity(sources.len());
                for source in sources {
                    there.push(match again(&source) {
                        Some(new) => session.add_wiki_source(of, &new).await?,
                        None => source,
                    });
                }
                Ok(there)
            },
            move |this, answer, cx| {
                this.is_busy = false;
                match answer {
                    Ok(sources) => this.sources = sources,
                    Err(error) => (this.of, this.trouble) = (before, Some(failure(&error, cx))),
                }
                cx.notify();
            },
        )
        .detach();
    }

    fn folders(&self) -> &[String] {
        self.folders.get(&self.of).map_or(&[], Vec::as_slice)
    }

    /// Asks for the name of a folder that is not there yet. It is there as soon as a page is in it.
    fn ask_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let begun = if self.folder.is_empty() { String::new() } else { format!("{}/", self.folder) };
        let choose = move |name: String, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.folder = name;
                cx.notify();
            });
            Task::ready(Ok(()))
        };
        AskName::new("New folder", "Folder name", "Create").now(begun).ask(choose, |(), _, _| {}, window, cx);
    }

    fn place(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut folders = self.folders().to_vec();
        if !self.folder.is_empty() && !folders.contains(&self.folder) {
            folders.push(self.folder.clone());
        }
        // The assistant puts a new page into one, unless somebody chooses it here.
        let is_automatic = self.is_new() && self.ai.ready().is_none_or(|ai| ai.ready);
        let mut options = vec![Picked::from(if is_automatic { "Automatic" } else { "No folder" })];
        options.extend(folders.iter().map(|folder| Picked::from(in_words(folder)).icon(Icon::Folder)));
        options.push(Picked::from("New folder").icon(Icon::Named("folder-add")).divided());
        let chosen = folders.iter().position(|folder| *folder == self.folder).map_or(0, |at| at + 1);
        let this = cx.weak_entity();
        Choice::new("folder", options, Some(chosen))
            .label("Folder")
            .on_pick(move |index, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match index {
                        0 => this.folder.clear(),
                        index if index <= folders.len() => this.folder.clone_from(&folders[index - 1]),
                        _ => this.ask_folder(window, cx),
                    }
                    cx.notify();
                });
            })
            .into_any_element()
    }

    /// Who sees what somebody writes here. For a new page they choose that, and it stays so while they change one.
    fn whose(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(id) = self.before.id {
            let whose = AccessChip::new("editor-access", Named::wiki_page(id), self.of).plain();
            return form_row("Visible to", whose, cx).into_any_element();
        }
        let this = cx.weak_entity();
        let pick = move |of: Audience, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.show_to(of, cx));
        };
        let choice = visible_to("whose-page", self.of, cx, pick);
        let mut means = seen_by_means(self.of, cx);
        if self.kind().is_some() && self.of != Audience::Private {
            means = format!("{means} Their assistants use it too.").into();
        }
        div().w_full().child(choice).child(form_words(means, cx)).into_any_element()
    }

    fn sources(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let rows: Vec<AnyElement> = self
            .sources
            .iter()
            .enumerate()
            .map(|(at, source)| {
                let mark = format!("[^{}]", at + 1);
                div()
                    .id(("source", at))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(9.))
                    .hover(|this| this.bg(c.subtle_hover))
                    .cursor_pointer()
                    .as_button(format!("Insert {}", title(source)), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.insert(at, window, cx)))
                    .child(div().flex_none().w(px(38.)).text_code(&style).text_color(c.accent_text).child(mark))
                    .child(source::icon(source).size(px(15.)).flex_none().text_color(c.text_secondary))
                    .child(div().flex_1().min_w_0().text_body(&style).truncate().child(title(source)))
                    .into_any_element()
            })
            .collect();
        let hint = match rows.is_empty() {
            true => "Files, emails, events, web pages and anything else in your hub that says where a fact comes from.",
            false => "The number after a fact is its source. Click a source to insert it.",
        };
        let add = Button::new("add-source", "Add source")
            .icon(Icon::Add)
            .on_click(cx.listener(|this, _, window, cx| this.ask_source(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().px(CARD_EDGE).text_label(&style).child("Sources"))
            .child(div().px(CARD_EDGE).text_caption(&style).child(hint))
            .child(div().mx(px(-10.)).children(rows))
            .child(div().flex().pt(px(4.)).child(add))
            .into_any_element()
    }
}

impl Writes for Editor {
    fn writes(&mut self) -> Option<(Entity<TextareaState>, &mut Vec<WikiFileCopy>)> {
        Some((self.text.clone(), &mut self.pictures))
    }

    fn has_trouble(&mut self, words: SharedString) {
        self.trouble = Some(words);
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_new = self.is_new();
        let kind = self.kind();
        let is_skill = kind == Some(Told::Skill);
        let has = |field: &Entity<TextareaState>| !field.read(cx).value().trim().is_empty();
        let is_there = !self.name.read(cx).value().trim().is_empty() && has(&self.text);
        let can_save = is_there && (is_new || self.is_changed(cx));
        // The assistant decides by it whether it reads the rest.
        let missing = (is_skill && can_save && !has(&self.about)).then(|| "Add a description".to_owned());
        let cancel = Button::cancel("cancel-page")
            .kind(Kind::Subtle)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Cancel)));
        let save = Button::new("save-page", if is_new { "Create" } else { "Save" })
            .primary()
            .busy(self.is_busy)
            .disabled(!can_save)
            .needs(missing)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let title = match kind {
            Some(Told::Skill) if is_new => "New skill",
            Some(Told::Skill) => "Edit skill",
            Some(Told::Instructions) => "Edit instructions",
            None if is_new => NEW_PAGE,
            None => "Edit page",
        };
        let toolbar = Toolbar::new(title).inner().right(cancel).right(save);
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        let is_writing = self.text.focus_handle(cx).is_focused(window);
        let label = if is_skill { SKILL_FILE } else { "Text" };
        let this = cx.weak_entity();
        let text = div()
            .id("text-with-pictures")
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| drop_files(this, paths, window, cx)))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| drop_from_hub(this, files, window, cx)))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().px(CARD_EDGE).text_label(&style).child(label))
            .child(
                div()
                    .rounded(style.metrics.control_radius)
                    .border_1()
                    .border_color(if is_writing { c.accent } else { c.field_edge })
                    .bg(if is_writing { c.field_focused } else { c.field })
                    .child(
                        Textarea::new(&self.text).appearance(false).text_reading(&style).aria_label(label).on_paste(
                            move |item, window, cx| {
                                this.update(cx, |this, cx| paste(this, item, window, cx)).unwrap_or(false)
                            },
                        ),
                    ),
            )
            .child(div().px(CARD_EDGE).text_caption(&style).child(if is_skill {
                "Markdown works: ## for a heading, - for a list, 1. for steps. To add a picture, paste or drop it here."
            } else {
                "Markdown works: ## for a heading, - for a list, [[Page name]] for a link to another page. To add a \
                 picture, paste or drop it here."
            }));
        let about = LongField::new(&self.about, if is_skill { "Description" } else { "Summary" }).grows();
        let about = div().w_full().child(about).children(is_skill.then(|| form_words(ABOUT_THE_DESCRIPTION, cx)));
        let whose = self.whose(cx);
        // Those are for what is known. What the assistant is told is a wish and not a fact, and it has a place already.
        let place = kind.is_none().then(|| self.place(cx));
        let sources = (kind.is_none() || !self.sources.is_empty()).then(|| self.sources(cx));
        let private = (kind.is_none() && self.of == Audience::Private).then(|| {
            let this = cx.weak_entity();
            switch("tell", "Use new facts in shared chats", !self.is_private, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.is_private = !on;
                    cx.notify();
                });
            })
        });
        let name = Field::new(&self.name, "Name").bare().large();
        // The assistant picks a skill by its description, so that is a part of what somebody writes.
        let (first, about) = if is_skill { (Some(about), None) } else { (None, Some(about)) };
        let content = div().id("wiki-editor").size_full().scrolls().px(PAGE_EDGE).pt(px(20.)).pb(px(48.)).child(
            page_column()
                .gap(px(16.))
                .child(smooth("trouble").in_gap(px(16.)).children(trouble))
                .child(FormGroup::new().child(name).children(first))
                .child(text)
                .child(FormGroup::new().child(whose).children(place).children(about).children(private))
                .children(sources),
        );
        screen(toolbar, content, cx)
    }
}
