//! What was kept from chats and conversations, and what somebody added. Pages rest on it.

use std::collections::HashSet;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, ScrollAnchor, ScrollHandle, SharedString, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, audiences, every_minute, failure, on_change, online, seen_by, seen_by_icon, show, thing,
    words::{ago, capital},
};
use hub_client::protocol::{
    Audience,
    wiki::{NewWikiMemo, WikiMemo},
};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Field, Icon, Kind, Notice, PAGE_WIDTH, Picked, StyledText, Tone, Toolbar,
    screen, smooth,
};
use uuid::Uuid;

use crate::source::short;

/// What the hub sends at once.
const AT_ONCE: usize = 50;

pub struct Memories {
    of: Audience,
    memos: Loaded<Vec<WikiMemo>>,
    /// There may be older ones.
    has_more: bool,
    is_loading: bool,
    new: Entity<InputState>,
    /// On their way out.
    gone: HashSet<Uuid>,
    /// The one that somebody came for.
    chosen: Option<Uuid>,
    /// It has not been in view yet.
    is_sought: bool,
    scroll: ScrollHandle,
    place: ScrollAnchor,
    trouble: Option<SharedString>,
    _typing: Subscription,
}

impl Memories {
    /// All of them, with this one in view.
    pub fn new(one: Option<(Audience, Uuid)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new = cx.new(|cx| InputState::new(window, cx).placeholder("Add a memory"));
        let typing = cx.subscribe_in(&new, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add(window, cx);
            }
        });
        on_change(cx, &["wiki"], |this, cx| this.load(0, cx));
        every_minute(cx);
        let scroll = ScrollHandle::new();
        let mut this = Self {
            of: one.map_or(Audience::Home, |(of, _)| of),
            memos: Loaded::Loading,
            has_more: false,
            is_loading: false,
            new,
            gone: HashSet::new(),
            chosen: one.map(|(_, id)| id),
            is_sought: one.is_some(),
            place: ScrollAnchor::for_handle(scroll.clone()),
            scroll,
            trouble: None,
            _typing: typing,
        };
        this.load(0, cx);
        this
    }

    /// Fetches the newest ones, or those after the first `skip`.
    fn load(&mut self, skip: usize, cx: &mut Context<Self>) {
        self.is_loading = true;
        let (session, of) = (Account::session(cx), self.of);
        let answer = online(cx, async move { session.wiki_memos(of, skip as u32).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if this.of != of {
                    return;
                }
                this.is_loading = false;
                match (answer, &mut this.memos) {
                    (Ok(more), Loaded::Ready(memos)) if skip > 0 => {
                        this.has_more = more.len() == AT_ONCE;
                        memos.extend(
                            more.into_iter()
                                .filter(|memo| memo.at < memos.last().map_or(memo.at, |last| last.at))
                                .collect::<Vec<_>>(),
                        );
                    }
                    (Ok(memos), _) => {
                        this.has_more = memos.len() == AT_ONCE;
                        this.memos = Loaded::Ready(memos);
                    }
                    (Err(error), Loaded::Ready(_)) => this.trouble = Some(failure(&error, cx)),
                    (Err(error), _) => this.memos = Loaded::Failed(failure(&error, cx)),
                }
                // It may be an old one.
                if let Loaded::Ready(memos) = &this.memos
                    && this.is_sought
                    && this.has_more
                    && !memos.iter().any(|memo| Some(memo.id) == this.chosen)
                {
                    this.load(memos.len(), cx);
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn turn_to(&mut self, of: Audience, cx: &mut Context<Self>) {
        if self.of != of {
            (self.of, self.memos, self.trouble, self.is_sought) = (of, Loaded::Loading, None, false);
            self.load(0, cx);
            cx.notify();
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.new.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.new.update(cx, |new, cx| new.set_value("", window, cx));
        let (session, memo) = (Account::session(cx), NewWikiMemo { of: self.of, text });
        let answer = online(cx, async move { session.add_wiki_memo(&memo).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
    }

    fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.gone.insert(id);
        let (session, of) = (Account::session(cx), self.of);
        let answer = online(cx, async move { session.forget_wiki_memo(of, id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.gone.remove(&id);
                match answer {
                    Ok(()) => {
                        if let Loaded::Ready(memos) = &mut this.memos {
                            memos.retain(|memo| memo.id != id);
                        }
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn line(&self, memo: &WikiMemo, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = memo.id;
        let mut about = Vec::new();
        about.extend(memo.by.clone());
        about.push(ago(memo.at));
        if memo.outside {
            about.push("From outside your home".into());
        }
        if !memo.pages.is_empty() {
            about.push(format!("Used in {}", memo.pages.join(", ")));
        }
        let has_quote = !memo.quote.is_empty() && memo.quote != memo.text;
        let origin = memo.talk.map(|talk| {
            let key = format!("{}:{talk}", if memo.is_chat { "messages" } else { "assistant" });
            Button::icon_only(("origin", id.as_u64_pair().1), Icon::Comment, "Open chat").on_click(move |_, _, cx| {
                if let Some(talk) = thing(&key, cx) {
                    show(talk, cx);
                }
            })
        });
        let is_chosen = self.chosen == Some(id);
        div()
            .id(("memory", id.as_u64_pair().1))
            .when(is_chosen, |this| this.anchor_scroll(Some(self.place.clone())).bg(c.selected))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(20.))
            .pr(px(10.))
            .py(px(10.))
            .when(!is_first, |this| this.border_t_1().border_color(c.divider))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_body(&style).child(memo.text.clone()))
                    .when(has_quote, |this| {
                        this.child(
                            div().text_caption(&style).child(SharedString::from(format!("“{}”", short(&memo.quote)))),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_caption(&style)
                            .text_color(c.text_tertiary)
                            .when(memo.private, |this| this.child(Icon::Lock.size(px(12.))))
                            .child(capital(&about.join(" · "))),
                    ),
            )
            .children(origin)
            .child(
                Button::icon_only(("remove", id.as_u64_pair().1), Icon::Delete, "Delete memory")
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))),
            )
            .into_any_element()
    }

    fn list(&self, memos: &[WikiMemo], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let rows: Vec<AnyElement> = memos
            .iter()
            .filter(|memo| !self.gone.contains(&memo.id))
            .enumerate()
            .map(|(at, memo)| self.line(memo, at == 0, cx))
            .collect();
        let count = memos.len();
        let more = self.has_more.then(|| {
            let more = Button::new("more-memories", "Show more")
                .kind(Kind::Subtle)
                .busy(self.is_loading)
                .on_click(cx.listener(move |this, _, _, cx| this.load(count, cx)));
            div().flex().justify_center().py(px(6.)).child(more)
        });
        if rows.is_empty() {
            let nothing = div().px(px(20.)).py(px(26.)).text_center().text_body(&style);
            return Card::new()
                .flush()
                .child(nothing.text_color(style.colors.text_secondary).child("No memories yet"))
                .into_any_element();
        }
        Card::new().flush().children(rows).children(more).into_any_element()
    }
}

impl Render for Memories {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_there = |memos: &Vec<WikiMemo>| memos.iter().any(|memo| Some(memo.id) == self.chosen);
        if self.is_sought && matches!(&self.memos, Loaded::Ready(memos) if is_there(memos)) {
            self.is_sought = false;
            // Where it is, is known once it has been drawn.
            self.place.scroll_to(window, cx);
            window.on_next_frame(|window, _| window.refresh());
        }
        let this = cx.weak_entity();
        let all = audiences(cx);
        let options = all.iter().map(|of| Picked::from(seen_by(*of, cx)).icon(seen_by_icon(*of))).collect();
        let selected = all.iter().position(|of| *of == self.of);
        let parts = Choice::new("whose-memories", options, selected).width(px(240.)).on_pick(move |index, _, cx| {
            let _ = this.update(cx, |this, cx| this.turn_to(all[index], cx));
        });
        let list = match &self.memos {
            Loaded::Ready(memos) => self.list(memos, cx),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let about = match self.of {
            Audience::Home => {
                "Facts that everyone at home and your assistant can use. Deleting one also removes it from the pages that use it."
            }
            Audience::Private => {
                "Only you and your assistant can see these. Deleting one also removes it from the pages that use it."
            }
            Audience::Circle(_) => {
                "Only the people in the group and their assistants can see these. Deleting one also removes it from the pages that use it."
            }
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Something went wrong").text(words));
        let content = div()
            .id("wiki-memories")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(28.))
            .pt(px(18.))
            .pb(px(48.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .max_w(PAGE_WIDTH)
                    .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about))
                    .child(div().flex().child(parts))
                    .child(smooth("trouble").children(trouble))
                    .child(Field::new(&self.new, "Add a memory").bare().icon(Icon::Add))
                    .child(list),
            );
        screen(Toolbar::new("Memories").inner(), content, cx)
    }
}
