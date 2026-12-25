//! Writes a whole page: its name, where it stands, and its text as Markdown.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Subscription, Window, div, px,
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
    ActiveStyle, Button, Choice, Field, Icon, Kind, NameForm, Notice, Picked, StyledText, Tone, Toolbar, ask_name, pt,
    screen, smooth, switch,
};
use uuid::Uuid;

use crate::{
    change::{unchanged, undo},
    source,
    words::path,
};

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
            private: self.is_private && self.of == Audience::Private,
            ..self.before.clone()
        }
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

    fn folders(&self) -> &[String] {
        self.folders.get(&self.of).map_or(&[], Vec::as_slice)
    }

    /// Asks for the name of a folder that is not there yet. It is there as soon as a page is in it.
    fn ask_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let begun = if self.folder.is_empty() { String::new() } else { format!("{}/", self.folder) };
        let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
            NameForm::new("Folder name", "Create", window, cx, move |name, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.folder = name;
                    cx.notify();
                });
            })
            .starting_with(&begun, window, cx)
        };
        ask_name("New folder", make, window, cx);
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
            let _ = this.update(cx, |this, cx| {
                this.of = of;
                cx.notify();
            });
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

    fn sources(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.sources.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows: Vec<AnyElement> = self
            .sources
            .iter()
            .enumerate()
            .map(|(at, source)| {
                let mark = format!("[^{}]", at + 1);
                let words = mark.clone();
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.text.update(cx, |text, cx| {
                            text.insert(words.clone(), window, cx);
                            text.focus(window, cx);
                        });
                    }))
                    .child(
                        div()
                            .flex_none()
                            .w(px(38.))
                            .font_family(style.mono_font.clone())
                            .text_size(pt(12.))
                            .text_color(c.accent_text)
                            .child(mark),
                    )
                    .child(source::icon(source).size(px(15.)).flex_none().text_color(c.text_secondary))
                    .child(div().flex_1().min_w_0().text_body(&style).truncate().child(source::title(source)))
                    .into_any_element()
            })
            .collect();
        let hint = "The number after a fact is its source. Click a source to insert it.";
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_label(&style).child("Sources"))
                .child(div().text_caption(&style).child(hint))
                .child(div().mx(px(-10.)).children(rows))
                .into_any_element(),
        )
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
        let is_new = self.before.id.is_none();
        let is_there = !self.name.read(cx).value().trim().is_empty() && !self.text.read(cx).value().trim().is_empty();
        let can_save = is_there && (is_new || self.is_changed(cx));
        let cancel = Button::new("cancel-page", "Cancel")
            .kind(Kind::Subtle)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Cancel)));
        let save = Button::new("save-page", if is_new { "Create" } else { "Save" })
            .primary()
            .busy(self.is_busy)
            .disabled(!can_save)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let toolbar = Toolbar::new(if is_new { "New page" } else { "Edit page" }).inner().right(cancel).right(save);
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
                        .child(
                            Textarea::new(&self.text)
                                .appearance(false)
                                .text_size(pt(14.))
                                .line_height(pt(23.))
                                .aria_label("Text"),
                        ),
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
        let content =
            div().id("wiki-editor").size_full().overflow_y_scroll().px(px(28.)).pt(px(20.)).pb(px(48.)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .max_w(px(820.))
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
                    .children(sources),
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
}
