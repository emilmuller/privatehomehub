//! What the AI knows and what it may do, in the settings. People can see all of it and change it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, Section, failure, online,
    words::{ago, capital},
};
use hub_client::{
    Error,
    protocol::ai::{AiEvent, Memory, Page, PageGoBack, PageKind, PageName, PageVersion, Permission},
};
use hub_ui::{ActiveStyle, Button, Card, Field, Icon, Kind, Notice, Segmented, StyledText, Tone, page, row};
use uuid::Uuid;

use crate::{
    jobs::{edges, nothing},
    look,
    naming::Naming,
    page::Assistant,
};

pub const MIND: Section =
    Section::new("assistant-mind", "Assistant", Icon::Sparkle, |window, cx| cx.new(|cx| Mind::new(window, cx)).into())
        .setting();

pub struct Mind {
    part: usize,
    pages: Loaded<Vec<Page>>,
    memories: Loaded<Vec<Memory>>,
    permissions: Loaded<Vec<Permission>>,
    page: Option<Open>,
    new_memory: Entity<InputState>,
    trouble: Option<gpui_kit::SharedString>,
    naming: Entity<Naming>,
    _typing: Subscription,
}

/// The page somebody reads.
struct Open {
    name: PageName,
    text: Entity<TextViewState>,
    history: Loaded<Vec<PageVersion>>,
}

const PARTS: [&str; 2] = ["What it knows", "What it may do"];

impl Mind {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_memory = cx.new(|cx| InputState::new(window, cx).placeholder("Something it should remember"));
        let typing = cx.subscribe_in(&new_memory, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.remember(window, cx);
            }
        });
        let mut this = Self {
            part: 0,
            pages: Loaded::Loading,
            memories: Loaded::Loading,
            permissions: Loaded::Loading,
            page: None,
            new_memory,
            trouble: None,
            naming: cx.new(|cx| Naming::new(window, cx)),
            _typing: typing,
        };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| match event {
            AiEvent::Reload => this.load(cx),
            AiEvent::MemoriesChanged => this.load_memories(cx),
            AiEvent::PagesChanged => this.load_pages(cx),
            _ => {}
        })
        .detach();
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_pages(cx);
        self.load_memories(cx);
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.permissions, async move { ai.permissions().await });
    }

    fn load_memories(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.memories, async move { ai.memories().await });
    }

    fn load_pages(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.pages().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(pages) => {
                        this.pages = Loaded::Ready(pages);
                        // The AI may have changed the one that is being read.
                        if let Some(name) = this.page.take().map(|open| open.name) {
                            this.read(name, cx);
                        }
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.pages.ready().is_none() {
                            this.pages = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    /// Does something on the hub. What changes comes back as news from there.
    fn ask(&mut self, call: impl Future<Output = Result<(), Error>> + Send + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                if this.trouble.is_some() {
                    // What was shown ahead of the hub may not be true.
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.new_memory.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.new_memory.update(cx, |state, cx| state.set_value("", window, cx));
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.add_memory(&text).await.map(drop) }, cx);
    }

    fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.memories {
            all.retain(|memory| memory.id != id);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.forget(id).await }, cx);
    }

    fn take(&mut self, key: String, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.permissions {
            all.retain(|permission| permission.key != key);
        }
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.take_permission(&key).await }, cx);
    }

    fn find(&self, name: &PageName) -> Option<&Page> {
        self.pages.ready()?.iter().find(|page| page.name == *name)
    }

    fn read(&mut self, name: PageName, cx: &mut Context<Self>) {
        let Some(page) = self.find(&name) else {
            self.page = None;
            return;
        };
        let words = plain_links(&page.text);
        let text = cx.new(|cx| TextViewState::markdown(&words, cx));
        self.page = Some(Open { name: name.clone(), text, history: Loaded::Loading });
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { (ai.page_history(&name).await, name) });
        cx.spawn(async move |this, cx| {
            let (answer, name) = answer.await;
            this.update(cx, |this, cx| {
                let history = match answer {
                    Ok(history) => Loaded::Ready(history),
                    Err(error) => Loaded::Failed(failure(&error, cx)),
                };
                if let Some(open) = this.page.as_mut().filter(|open| open.name == name) {
                    open.history = history;
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn trouble(&self) -> Option<AnyElement> {
        let words = self.trouble.clone()?;
        Some(Notice::new(Tone::Caution, "That did not work").text(words).into_any_element())
    }

    fn knowledge(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let pages = self.pages.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Book,
                    "No notes yet",
                    "While it helps you, it writes down what it learns about your home and how it does things best.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, page)| {
                let icon = if page.kind == PageKind::Skill { Icon::Idea } else { Icon::Book };
                let name = page.name.clone();
                let whose = if name.shared { Icon::People } else { Icon::Lock };
                div()
                    .id(("page", index))
                    .cursor_pointer()
                    .map(|this| edges(this, index == 0, index + 1 == all.len(), &style))
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.read(name.clone(), cx)))
                    .child(row(
                        icon.size(px(20.)).text_color(c.accent_text),
                        capital(&page.name.name),
                        page.about.clone(),
                        vec![
                            whose.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                            Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary).into_any_element(),
                        ],
                        index == 0,
                        cx,
                    ))
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let memories = self.memories.show(cx, |all| {
            let rows = all.iter().map(|memory| {
                let id = memory.id;
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(44.))
                    .pl(px(20.))
                    .pr(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.divider)
                    .child(div().flex_1().min_w_0().text_body(&style).line_height(px(20.)).child(memory.text.clone()))
                    .child(
                        Button::icon_only(("forget", id.as_u64_pair().1), Icon::Close, "Forget this")
                            .on_click(cx.listener(move |this, _, _, cx| this.forget(id, cx))),
                    )
            });
            let field = Field::new(&self.new_memory, "Something it should remember").bare();
            Card::new()
                .flush()
                .children(rows.collect::<Vec<_>>())
                .child(div().px(px(20.)).py(px(12.)).child(field))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading("Remembered about you", "Only you and your AI see this.", cx))
            .child(memories)
            .child(div().h(px(10.)))
            .child(heading("Its notes", "It writes, links and corrects them by itself, from what you do together.", cx))
            .child(pages)
            .into_any_element()
    }

    fn open_page(&self, open: &Open, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let page = self.find(&open.name)?;
        let whose = if page.name.shared { "For everybody at home" } else { "Only for you" };
        let about = format!("{whose} · Changed {}", ago(page.changed_at));
        let links = page.links.iter().filter_map(|link| {
            let found = self.pages.ready()?.iter().find(|other| other.name.name.eq_ignore_ascii_case(link))?;
            let name = found.name.clone();
            Some(
                Button::new(gpui_kit::SharedString::from(format!("link-{link}")), capital(link))
                    .icon(Icon::Book)
                    .on_click(cx.listener(move |this, _, _, cx| this.read(name.clone(), cx))),
            )
        });
        let links: Vec<_> = links.collect();
        let text = TextView::new(&open.text)
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(c.text);
        let removed = page.name.clone();
        let history = open.history.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, version)| {
                let to = PageGoBack { page: open.name.clone(), version: version.id };
                let actions = if index == 0 {
                    Vec::new()
                } else {
                    let back =
                        Button::new(("back", index), "Go back to this").on_click(cx.listener(move |this, _, _, cx| {
                            let (ai, to) = (Account::session(cx).ai(), to.clone());
                            this.ask(async move { ai.page_go_back(&to).await }, cx);
                        }));
                    vec![back.into_any_element()]
                };
                let why = if version.why.is_empty() { "Written" } else { &version.why };
                let front = Icon::History.size(px(16.)).text_color(c.text_tertiary);
                row(front, why.to_owned(), capital(&ago(version.page.changed_at)), actions, index == 0, cx)
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        });
        let page = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(Button::icon_only("all", Icon::Back, "All notes").on_click(cx.listener(|this, _, _, cx| {
                        this.page = None;
                        cx.notify();
                    })))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_subtitle(&style).truncate().child(capital(&page.name.name)))
                            .child(div().text_caption(&style).child(about)),
                    )
                    .child(Button::new("remove-page", "Remove").kind(Kind::Danger).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let (ai, name) = (Account::session(cx).ai(), removed.clone());
                            this.page = None;
                            this.ask(async move { ai.remove_page(&name).await }, cx);
                        },
                    ))),
            )
            .child(Card::new().child(text))
            .when(!links.is_empty(), |this| this.child(div().flex().flex_wrap().gap(px(8.)).children(links)))
            .child(heading("How it came to this", "Every version is kept, also when it changes its mind.", cx))
            .child(history);
        Some(page.into_any_element())
    }

    fn allowed(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        self.permissions.show(cx, |all| {
            if all.is_empty() {
                return nothing(
                    Icon::Shield,
                    "It asks every time",
                    "Before something of yours could leave your private space, it needs your permission. What you allow \
                     for good is listed here, and you can take it back.",
                    cx,
                );
            }
            let rows = all.iter().enumerate().map(|(index, permission)| {
                let key = permission.key.clone();
                let take = Button::new(("take", index), "Ask me again")
                    .on_click(cx.listener(move |this, _, _, cx| this.take(key.clone(), cx)));
                row(
                    Icon::Shield.size(px(20.)).text_color(style.colors.accent_text),
                    permission.about.clone(),
                    format!("Allowed {}", ago(permission.created_at)),
                    vec![take.into_any_element()],
                    index == 0,
                    cx,
                )
            });
            Card::new().flush().children(rows.collect::<Vec<_>>()).into_any_element()
        })
    }
}

impl Render for Mind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let parts = Segmented::new("parts", &PARTS, self.part, move |part, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.part = part;
                this.page = None;
                this.trouble = None;
                cx.notify();
            });
        });
        let shown = match self.part {
            0 => {
                let open = self.page.as_ref().and_then(|open| self.open_page(open, cx));
                open.unwrap_or_else(|| self.knowledge(cx))
            }
            _ => self.allowed(cx),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.naming.clone())
            .child(div().flex().child(parts))
            .children(self.trouble())
            .child(shown);
        page(
            "mind",
            "Assistant",
            "What you call your assistant, what it knows about you, and what you let it do. You can change all of it.",
            body,
            cx,
        )
    }
}

fn heading(title: &'static str, text: &'static str, cx: &Context<Mind>) -> impl IntoElement + use<> {
    let style = cx.style();
    div().child(div().text_strong(&style).child(title)).child(div().text_caption(&style).child(text))
}

/// `[[name]]` and `[[name|words]]` as emphasised words. What they lead to is listed under the text.
fn plain_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        out.push_str(before);
        let Some((link, more)) = after.split_once("]]") else {
            out.push_str("[[");
            rest = after;
            continue;
        };
        out.push_str(&format!("**{}**", link.rsplit('|').next().unwrap_or(link).trim()));
        rest = more;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_become_words() {
        assert_eq!(plain_links("The [[garden]] and [[Anna|her]] plants [["), "The **garden** and **her** plants [[");
    }
}
