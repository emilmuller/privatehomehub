//! Writes a whole page: its name, where it stands, and its text as Markdown.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Subscription, Task, Window, div, px,
};
use hub_app::{Account, can_undo, failure, online, seen_by, seen_by_icon, seen_by_means, visible_to};
use hub_client::{
    Session,
    protocol::{
        Audience,
        wiki::{SaveWikiPage, WikiPage, WikiSource},
    },
};
use hub_ui::{
    ActiveStyle, AskName, Button, Choice, Field, Icon, Kind, Notice, PAGE_WIDTH, Picked, Scrolls, StyledText, Tone,
    Toolbar, screen, smooth, switch,
};
use uuid::Uuid;

use crate::{
    change::{unchanged, undo},
    source,
    words::path,
};

/// What a page is called that has no name yet.
pub const NEW_PAGE: &str = "New page";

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
    about: Entity<InputState>,
    text: Entity<TextareaState>,
    is_private: bool,
    sources: Vec<WikiSource>,
    is_busy: bool,
    trouble: Option<SharedString>,
    _typing: [Subscription; 3],
}

impl Editor {
    pub fn of(
        page: &WikiPage,
        folders: HashMap<Audience, Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sources = page.sources.clone();
        Self::new(unchanged(page), sources, folders, window, cx)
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
        let page = SaveWikiPage {
            of,
            id: None,
            folder,
            name: name.into(),
            about: String::new(),
            always: false,
            private: false,
            text: String::new(),
            version: 0,
            shown: Vec::new(),
            sources: Vec::new(),
        };
        Self::new(page, Vec::new(), folders, window, cx)
    }

    fn new(
        mut page: SaveWikiPage,
        sources: Vec<WikiSource>,
        folders: HashMap<Audience, Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // What the sources are stands beside the text, and the hub writes it anew every time.
        page.text = without_definitions(&page.text);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Page name").default_value(page.name.clone()));
        let about = cx.new(|cx| {
            InputState::new(window, cx).placeholder("One sentence about this page").default_value(page.about.clone())
        });
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(14, 2000)
                .placeholder("Write one fact per line")
                .default_value(page.text.clone())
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
        Self {
            of: page.of,
            folder: page.folder.clone(),
            before: page,
            folders,
            name,
            about,
            text,
            is_private: false,
            sources,
            is_busy: false,
            trouble: None,
            _typing: typing,
        }
    }

    fn now(&self, cx: &App) -> SaveWikiPage {
        SaveWikiPage {
            of: self.of,
            folder: self.folder.clone(),
            name: self.name.read(cx).value().trim().to_owned(),
            about: self.about.read(cx).value().trim().to_owned(),
            text: self.text.read(cx).value().to_string(),
            sources: self.sources.iter().map(|source| source.id).collect(),
            private: self.is_private && self.of == Audience::Private,
            ..self.before.clone()
        }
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
        let (before, now) = (self.before.clone(), self.now(cx));
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        let answer = online(cx, async move { session.save_wiki_page(&now).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(saved) => {
                        let (of, id) = (saved.page.card.of, saved.page.card.id);
                        let after = unchanged(&saved.page);
                        match before.id {
                            Some(_) => can_undo(move |session| undo(session, before, after), cx),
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
        })
        .detach();
        cx.notify();
    }

    /// Puts the number of a source behind the line where somebody writes.
    fn insert(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            let value = text.value();
            let place = behind_line(&value, text.cursor());
            let before = &value[..place];
            let space = if before.is_empty() || before.ends_with(']') { "" } else { " " };
            text.set_selected_range(place..place, cx);
            text.insert(format!("{space}[^{}]", at + 1), window, cx);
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
        let answer = online(cx, async move {
            let mut there = Vec::with_capacity(sources.len());
            for source in sources {
                there.push(match source::again(&source) {
                    Some(new) => session.add_wiki_source(of, &new).await?,
                    None => source,
                });
            }
            Ok(there)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(sources) => this.sources = sources,
                    Err(error) => (this.of, this.trouble) = (before, Some(failure(&error, cx))),
                }
                cx.notify();
            })
        })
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
        let mut options = vec![Picked::from("No folder")];
        options.extend(folders.iter().map(|folder| Picked::from(path(folder)).icon(Icon::Folder)));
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
        let style = cx.style();
        let c = &style.colors;
        if self.before.id.is_some() {
            return div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.text_secondary)
                .child(seen_by_icon(self.of).size(px(13.)).flex_none())
                .child(SharedString::from(format!("Visible to: {}", seen_by(self.of, cx))))
                .into_any_element();
        }
        let this = cx.weak_entity();
        let pick = move |of: Audience, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.show_to(of, cx));
        };
        let choice = visible_to("whose-page", self.of, cx, pick).width(px(240.));
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().flex().child(choice))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(seen_by_means(self.of, cx)))
            .into_any_element()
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
                    .on_click(cx.listener(move |this, _, window, cx| this.insert(at, window, cx)))
                    .child(div().flex_none().w(px(38.)).text_code(&style).text_color(c.accent_text).child(mark))
                    .child(source::icon(source).size(px(15.)).flex_none().text_color(c.text_secondary))
                    .child(div().flex_1().min_w_0().text_body(&style).truncate().child(source::title(source)))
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
            .child(div().text_label(&style).child("Sources"))
            .child(div().text_caption(&style).child(hint))
            .child(div().mx(px(-10.)).children(rows))
            .child(div().flex().pt(px(4.)).child(add))
            .into_any_element()
    }
}

/// Where the number of a source goes, which is behind the words of a line. `cursor` is where somebody writes.
fn behind_line(text: &str, cursor: usize) -> usize {
    // Nobody has been in the text yet.
    let cursor = if cursor == 0 { text.len() } else { cursor };
    let mut before = &text[..text[cursor..].find('\n').map_or(text.len(), |end| cursor + end)];
    loop {
        before = before.trim_end();
        let begins = before.rfind('\n').map_or(0, |end| end + 1);
        let line = before[begins..].trim_start();
        let Some(row) = line.strip_prefix('|').and_then(|row| row.strip_suffix('|')) else { return before.len() };
        if row.contains(|letter| !matches!(letter, '|' | '-' | ':' | ' ')) {
            // The last bar of a table stays the last.
            return before[..before.len() - 1].trim_end().len();
        }
        // This only separates the header from the rows.
        before = &before[..begins];
    }
}

/// The text without the lines at its end that say what the sources are.
fn without_definitions(text: &str) -> String {
    let is_definition = |line: &&str| line.strip_prefix("[^").is_some_and(|rest| rest.contains("]:"));
    let lines: Vec<&str> = text.lines().filter(|line| !is_definition(line)).collect();
    lines.join("\n").trim_end().to_owned()
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let is_new = self.is_new();
        let is_there = !self.name.read(cx).value().trim().is_empty() && !self.text.read(cx).value().trim().is_empty();
        let can_save = is_there && (is_new || self.is_changed(cx));
        let cancel = Button::cancel("cancel-page")
            .kind(Kind::Subtle)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Cancel)));
        let save = Button::new("save-page", if is_new { "Create" } else { "Save" })
            .primary()
            .busy(self.is_busy)
            .disabled(!can_save)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let toolbar = Toolbar::new(if is_new { NEW_PAGE } else { "Edit page" }).inner().right(cancel).right(save);
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Couldn't save").text(words));
        let is_writing = self.text.focus_handle(cx).is_focused(window);
        let text =
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(div().text_label(&style).child("Text"))
                .child(
                    div()
                        .rounded(style.metrics.control_radius)
                        .border_1()
                        .border_color(if is_writing { c.accent } else { c.field_edge })
                        .bg(if is_writing { c.field_focused } else { c.field })
                        .child(Textarea::new(&self.text).appearance(false).text_reading(&style).aria_label("Text")),
                )
                .child(div().text_caption(&style).child(
                    "Markdown works: ## for a heading, - for a list, [[Page name]] for a link to another page.",
                ));
        let (whose, place, sources) = (self.whose(cx), self.place(cx), self.sources(cx));
        let private = (self.of == Audience::Private).then(|| {
            let this = cx.weak_entity();
            switch("keep-private", "Don't use new facts in shared chats", self.is_private, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.is_private = on;
                    cx.notify();
                });
            })
        });
        let content = div().id("wiki-editor").size_full().scrolls().px(px(28.)).pt(px(20.)).pb(px(48.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .max_w(PAGE_WIDTH)
                .child(smooth("trouble").children(trouble))
                .child(whose)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(12.))
                        .child(div().flex_1().min_w(px(240.)).child(Field::new(&self.name, "Name")))
                        .child(div().w(px(240.)).child(place)),
                )
                .child(Field::new(&self.about, "Summary"))
                .child(text)
                .children(private)
                .child(sources),
        );
        screen(toolbar, content, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_sources_are_is_not_part_of_the_text() {
        let text = "Size 38 [^1]\n\n## Shoes\nRed\n\n[^1]: “38 now”, Anna\n[^2]: Bill\n";
        assert_eq!(without_definitions(text), "Size 38 [^1]\n\n## Shoes\nRed");
    }
    #[test]
    fn the_number_of_a_source_stands_behind_the_words() {
        let text = "Leaks since May\n\n| Code | Means |\n|---|---|\n| E04 | Too little water |\n";
        let behind = |words: &str| {
            let place = behind_line(text, text.find(words).unwrap() + 1);
            text[..place].lines().last().unwrap().to_owned()
        };
        assert_eq!(behind("since"), "Leaks since May");
        assert_eq!(behind("Code"), "| Code | Means");
        assert_eq!(behind("---|---"), "| Code | Means");
        assert_eq!(behind("little"), "| E04 | Too little water");
        assert_eq!(behind_line(text, 16), 15, "a new line that is still empty");
        assert_eq!(behind_line(text, 0), text.len() - 3, "nobody has been in the text");
        assert_eq!(behind_line("", 0), 0);
    }
}
