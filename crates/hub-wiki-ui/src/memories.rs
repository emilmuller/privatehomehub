//! What was kept from chats and conversations, and what somebody added. Pages rest on it.
//!
//! Each of them says who sees it, and whoever said it can change that. So this is also where somebody finds what others got
//! to know from them, and hides it again.

use std::collections::HashSet;

use gpui_kit::component::{
    Selectable,
    input::{InputEvent, InputState},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, ScrollAnchor, ScrollHandle, SharedString, Subscription, Window, div, point, px,
};
use hub_app::{
    AccessChip, Account, AskHub, Loaded, ToShare, audiences, can_restore, every_minute, failure, go_to, on_change,
    seen_by_means, seen_by_option, share, visible_to, words::shortened,
};
use hub_client::protocol::{
    Audience,
    changes::DeletedBy,
    homes::WIKI,
    search::Named,
    wiki::{NewWikiMemo, SaidIn, WikiMemo},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Card, Choice, Field, Icon, Kind, LineAbove, Notice, PAGE_EDGE, Picked, Scrolls,
    StyledText, Tone, Toolbar, in_order, intro, page_column, region, screen, smooth,
};
use hub_views::wiki::{memory, quote};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    INSTRUCTIONS,
    source::{icon_of_place, said},
};

/// What the hub sends at once.
const AT_ONCE: usize = 50;

/// Which ones somebody looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    All,
    /// Those that this person has said and that others see.
    Shared,
    Of(Audience),
}

pub struct Memories {
    which: Which,
    memos: Loaded<Vec<WikiMemo>>,
    /// There may be older ones.
    has_more: bool,
    is_loading: bool,
    new: Entity<InputState>,
    /// Somebody writes a new one. The others come first until then.
    is_adding: bool,
    /// Who sees the new one.
    new_of: Audience,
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
        let typing = cx.subscribe_in(&new, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            _ => cx.notify(),
        });
        on_change(cx, &["wiki"], |this, cx| this.load(None, cx));
        every_minute(cx);
        let scroll = ScrollHandle::new();
        let mut this = Self {
            which: Which::All,
            memos: Loaded::Loading,
            has_more: false,
            is_loading: false,
            new,
            is_adding: false,
            new_of: Audience::OF_NEW,
            gone: HashSet::new(),
            chosen: one.map(|(_, id)| id),
            is_sought: one.is_some(),
            place: ScrollAnchor::for_handle(scroll.clone()),
            scroll,
            trouble: None,
            _typing: typing,
        };
        this.load(None, cx);
        this
    }

    /// Fetches the newest ones, or those that are older than `before`.
    fn load(&mut self, before: Option<Uuid>, cx: &mut Context<Self>) {
        self.is_loading = true;
        let (session, which) = (Account::session(cx), self.which);
        cx.ask(
            async move {
                match which {
                    Which::All => session.wiki_memos(None, before).await,
                    Which::Shared => session.shared_wiki_memos(before).await,
                    Which::Of(of) => session.wiki_memos(of, before).await,
                }
            },
            move |this, answer, cx| {
                if this.which != which {
                    return;
                }
                this.is_loading = false;
                match (answer, &mut this.memos) {
                    (Ok(more), Loaded::Ready(memos)) if before.is_some() => {
                        // Everything may have been loaded again meanwhile.
                        if memos.last().map(|last| last.id) == before {
                            this.has_more = more.len() == AT_ONCE;
                            memos.extend(more);
                        }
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
                    this.load(memos.last().map(|last| last.id), cx);
                }
                cx.notify();
            },
        )
        .detach();
    }

    fn turn_to(&mut self, which: Which, cx: &mut Context<Self>) {
        if self.which != which {
            (self.which, self.memos, self.trouble, self.is_sought) = (which, Loaded::Loading, None, false);
            self.load(None, cx);
            cx.notify();
        }
    }

    /// Shows where somebody writes a new one, or puts it away.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_adding = !self.is_adding;
        if self.is_adding {
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.new.update(cx, |new, cx| new.focus(window, cx));
        }
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.new.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.new.update(cx, |new, cx| new.set_value("", window, cx));
        self.is_adding = false;
        let (session, memo) = (Account::session(cx), NewWikiMemo { of: self.new_of, text });
        cx.ask(async move { session.add_wiki_memo(&memo).await }, |this, answer, cx| {
            this.trouble = answer.err().map(|error| failure(&error, cx));
            cx.notify();
        })
        .detach();
    }

    fn remove(&mut self, of: Audience, id: Uuid, cx: &mut Context<Self>) {
        self.gone.insert(id);
        let session = Account::session(cx);
        cx.ask(async move { session.delete_wiki_memo(of, id).await }, move |this, answer, cx| {
            this.gone.remove(&id);
            match answer {
                Ok(DeletedBy { change }) => {
                    if let Loaded::Ready(memos) = &mut this.memos {
                        memos.retain(|memo| memo.id != id);
                    }
                    can_restore("Memory deleted", change, cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn line(&self, memo: &WikiMemo, is_first: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (id, of) = (memo.id, memo.of);
        let about = memory(memo, &ZonedDateTime::now(), region());
        let origin = memo.talk.and_then(|talk| said(talk, memo.message, memo.said_in, cx)).map(|go| {
            let opens = if memo.said_in == SaidIn::Post { "Open post" } else { "Open chat" };
            Button::icon_only(("origin", id.as_u64_pair().1), icon_of_place(memo.said_in), opens)
                .on_click(move |_, window, cx| go(window, cx))
        });
        let share = (memo.said_by == Some(cx.global::<Account>().me.user_id)).then(|| {
            let name = shortened(&memo.text, 60);
            Button::icon_only(("share", id.as_u64_pair().1), Icon::Named("share"), "Share")
                .on_click(move |_, window, cx| share(ToShare::new(WIKI, id, name.clone()), window, cx))
        });
        let is_chosen = self.chosen == Some(id);
        div()
            .id(("memory", id.as_u64_pair().1))
            .when(is_chosen, |this| this.anchor_scroll(Some(self.place.clone())).bg(c.selected))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(CARD_EDGE)
            .pr(px(6.))
            .py(px(10.))
            .when(!is_first, |this| this.line_above(&style))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_body(&style).child(memo.text.clone()))
                    .children(quote(memo).map(|quote| div().text_caption(&style).child(quote)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_caption(&style)
                            .text_color(c.text_tertiary)
                            .child(AccessChip::new(("access", id.as_u64_pair().1), Named::memory(id), of).plain())
                            .child(format!("· {about}")),
                    ),
            )
            .children(origin)
            .children(share)
            .child(
                Button::icon_only(("remove", id.as_u64_pair().1), Icon::Delete, "Delete memory")
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(of, id, cx))),
            )
            .into_any_element()
    }

    fn list(&self, memos: &[WikiMemo], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let rows: Vec<_> = memos
            .iter()
            .filter(|memo| !self.gone.contains(&memo.id))
            .enumerate()
            .map(|(at, memo)| (memo.id, self.line(memo, at == 0, cx)))
            .collect();
        let last = memos.last().map(|last| last.id);
        let more = self.has_more.then(|| {
            let more = Button::new("more-memories", "Show more")
                .kind(Kind::Subtle)
                .busy(self.is_loading)
                .on_click(cx.listener(move |this, _, _, cx| this.load(last, cx)));
            div().flex().justify_center().py(px(6.)).child(more)
        });
        if rows.is_empty() {
            let nothing = div().px(px(20.)).py(px(26.)).text_center().text_body(&style);
            return Card::new()
                .flush()
                .child(nothing.text_color(style.colors.text_secondary).child("No memories yet"))
                .into_any_element();
        }
        Card::new().flush().child(in_order("memories", px(0.), rows)).children(more).into_any_element()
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
        let mut all = vec![Which::All, Which::Shared];
        all.extend(audiences(cx).into_iter().map(Which::Of));
        let option = |which: &Which| match which {
            Which::All => Picked::from("All").icon(Icon::Notes),
            Which::Shared => Picked::from("Shared by you").icon(Icon::Named("share")),
            Which::Of(of) => seen_by_option(*of, cx),
        };
        let options = all.iter().map(option).collect();
        let selected = all.iter().position(|which| *which == self.which);
        let parts = Choice::new("whose-memories", options, selected).width(px(240.)).on_pick(move |index, _, cx| {
            let _ = this.update(cx, |this, cx| this.turn_to(all[index], cx));
        });
        let this = cx.weak_entity();
        let for_whom = visible_to("new-memory-for", self.new_of, cx, move |of, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.new_of = of;
                cx.notify();
            });
        });
        let is_writing = !self.new.read(cx).value().trim().is_empty();
        let add = Button::new("add-memory", "Add")
            .primary()
            .disabled(!is_writing)
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let new = self.is_adding.then(|| {
            Card::new().child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap(px(10.))
                            .child(div().flex_1().min_w(px(260.)).child(Field::new(&self.new, "New memory")))
                            .child(for_whom.width(px(210.)))
                            .child(add),
                    )
                    .child(
                        div()
                            .text_caption(&style)
                            .text_color(style.colors.text_secondary)
                            .child(seen_by_means(self.new_of, cx)),
                    ),
            )
        });
        let list = match &self.memos {
            Loaded::Ready(memos) => self.list(memos, cx),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let about = "Facts from your chats that your assistant uses in the wiki. If you delete one or hide it from others, \
                     it's also removed from their pages. How your assistant should do things is under Instructions.";
        let instructions = Button::new("open-instructions", "Open instructions")
            .small()
            .on_click(|_, _, cx| go_to(INSTRUCTIONS.id, cx));
        let about =
            div().flex().items_end().gap(px(12.)).child(intro(about, cx).flex_1().min_w_0()).child(instructions);
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Something went wrong").text(words));
        let content = div()
            .id("wiki-memories")
            .size_full()
            .scrolls()
            .track_scroll(&self.scroll)
            .px(PAGE_EDGE)
            .pt(px(18.))
            .pb(px(48.))
            .child(
                page_column()
                    .gap(px(16.))
                    .child(about)
                    .child(smooth("new").in_gap(px(16.)).children(new))
                    .child(smooth("trouble").in_gap(px(16.)).children(trouble))
                    .child(div().flex().child(parts))
                    .child(list),
            );
        let ask = Button::new("new-memory", "New memory").icon(Icon::Add).selected(self.is_adding);
        let ask = ask.on_click(cx.listener(|this, _, window, cx| this.ask(window, cx)));
        screen(Toolbar::new("Memories").inner().right(ask), content, cx)
    }
}
