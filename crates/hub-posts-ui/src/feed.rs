//! The page: where somebody writes, and under it everything there is to read, the newest first.
//!
//! Nothing jumps here. A new post glides open for whoever is at the top. For everybody else what they read stays where
//! it is, and a button says that there is something new.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, ExternalPaths, ListAlignment, ListOffset, ListState, Pixels, Role, Subscription, Task,
    Window, div, list, px,
};
use hub_app::{Account, DraggedFiles, Loaded, keep_in, on_change, online};
use hub_client::{
    Source,
    protocol::{Post, Posts},
};
use hub_ui::{ActiveStyle, Card, Icon, Notice, StyledText, Tone, Toolbar, motion::Rise, progress_ring, screen, smooth};
use uuid::Uuid;

use crate::{
    SIGN, TOPICS,
    card::{PostCard, WriteAgain},
    composer::{Composer, Wrote},
    outbox::Outbox,
};

/// As wide as is good to read.
pub const WIDTH: Pixels = px(640.);
/// Room between the cards.
const GAP: Pixels = px(16.);
/// So many posts come at a time.
const SOME: u32 = 20;
/// Pictures of a post can change many times in a row, such as while the hub makes smaller ones of them.
const CALM: Duration = Duration::from_millis(1500);
/// As long as something needs to fold away.
const FOLDS: Duration = Duration::from_millis(220);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Composer,
    Post(Uuid),
    End,
}

pub struct Feed {
    posts: Loaded<Posts>,
    /// How many posts the page asks for.
    count: Rc<Cell<u32>>,
    fetch: Rc<dyn Fn(&mut Context<Self>)>,
    /// Asks again in a moment.
    later: Option<Task<()>>,
    composer: Entity<Composer>,
    outbox: Entity<Outbox>,
    cards: HashMap<Uuid, Entity<PostCard>>,
    rows: Vec<Row>,
    list: ListState,
    /// They have no height yet, and get it with the next frame.
    opening: HashSet<Uuid>,
    /// They are gone, and fold away.
    leaving: HashSet<Uuid>,
    /// Those that came while somebody was further down, with who wrote them.
    above: Vec<(Uuid, String)>,
    /// The way back to the top.
    rises: Option<Instant>,
    /// Marked as new for as long as somebody stays.
    new: HashSet<Uuid>,
    /// Every post that the hub has had since the page is there.
    known: HashSet<Uuid>,
    /// How many posts there were when the page asked for more.
    asked_with: usize,
    is_telling: bool,
    _changes: [Subscription; 3],
}

impl Feed {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let count = Rc::new(Cell::new(SOME));
        let fetch = Loaded::fetcher(|this: &mut Self| &mut this.posts, {
            let count = count.clone();
            move |session| {
                let count = count.get();
                async move { session.posts(count).await }
            }
        });
        let fetch: Rc<dyn Fn(&mut Context<Self>)> = Rc::new(fetch);
        fetch(cx);
        on_change(cx, TOPICS, |this, cx| this.fetch.clone()(cx));
        on_change(cx, &["files"], |this, cx| {
            if this.later.is_none() {
                this.later = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CALM).await;
                    let _ = this.update(cx, |this, cx| {
                        this.later = None;
                        this.fetch.clone()(cx);
                    });
                }));
            }
        });
        // How long ago something was has to grow by itself.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let composer = cx.new(|cx| Composer::new(window, cx));
        let outbox = Outbox::of(cx);
        let here = cx.entity();
        let changes = [
            cx.subscribe(&composer, |this, _, Wrote(draft), cx| {
                this.outbox.update(cx, |outbox, cx| outbox.send(draft.clone(), cx));
                this.go_up(cx);
            }),
            cx.observe_in(&outbox, window, |this, _, window, cx| this.arrange(window, cx)),
            cx.observe_in(&here, window, |this, _, window, cx| this.arrange(window, cx)),
        ];
        let list = ListState::new(2, ListAlignment::Top, px(800.));
        Self {
            posts: Loaded::Loading,
            count,
            fetch,
            later: None,
            composer,
            outbox,
            cards: HashMap::new(),
            rows: vec![Row::Composer, Row::End],
            list,
            opening: HashSet::new(),
            leaving: HashSet::new(),
            above: Vec::new(),
            rises: None,
            new: HashSet::new(),
            known: HashSet::new(),
            asked_with: 0,
            is_telling: false,
            _changes: changes,
        }
    }

    /// Goes to where somebody can write.
    pub fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_up(cx);
        self.composer.update(cx, |composer, cx| composer.focus(window, cx));
    }

    fn is_at_top(&self) -> bool {
        let ListOffset { item_ix, offset_in_item } = self.list.logical_scroll_top();
        item_ix == 0 && offset_in_item < px(4.)
    }

    fn go_up(&mut self, cx: &mut Context<Self>) {
        if !self.is_at_top() {
            self.rises = Some(Instant::now());
        }
        cx.notify();
    }

    /// One step on the way to the top: fast at first, then gently to a stop.
    fn rise(&mut self, window: &Window, cx: &App) {
        const LONGEST: Duration = Duration::from_millis(900);
        let Some(since) = self.rises else { return };
        let far = -self.list.scroll_px_offset_for_scrollbar().y;
        if self.is_at_top() || since.elapsed() > LONGEST || cx.reduce_motion() {
            self.rises = None;
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            return;
        }
        self.list.scroll_by(-(far * 0.22).max(px(6.)));
        window.request_animation_frame();
    }

    /// Makes the rows fit what there is now.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let posts: Vec<Post> = self.posts.ready().map(|posts| posts.posts.clone()).unwrap_or_default();
        self.known.extend(posts.iter().map(|post| post.id));
        // What the hub had and has no more is gone, although it was sent from here a moment ago.
        let mut leaving = self.outbox.read(cx).all();
        leaving.retain(|leaving| !self.known.contains(&leaving.draft.id));
        let all: Vec<Post> = leaving.iter().map(|leaving| leaving.as_post(cx)).chain(posts).collect();

        for post in &all {
            if !self.cards.contains_key(&post.id) {
                let card = cx.new(|cx| PostCard::new(post.clone(), window, cx));
                cx.subscribe_in(&card, window, Self::write_again).detach();
                self.cards.insert(post.id, card);
            }
            let is_new = post.is_new || self.new.contains(&post.id);
            self.cards[&post.id].update(cx, |card, cx| {
                match leaving.iter().find(|leaving| leaving.draft.id == post.id) {
                    Some(leaving) => card.show_leaving(leaving, cx),
                    None => card.show(post, cx),
                }
                card.mark_new(is_new, cx);
            });
        }
        let posts = all.iter().map(|post| Row::Post(post.id));
        let rows: Vec<Row> = [Row::Composer].into_iter().chain(posts).chain([Row::End]).collect();
        self.set_rows(rows, &all, cx);
    }

    fn set_rows(&mut self, mut rows: Vec<Row>, posts: &[Post], cx: &mut Context<Self>) {
        let had_posts = self.rows.iter().any(|row| matches!(row, Row::Post(_)));
        // Those that are gone keep their place until they have folded away.
        for (at, row) in self.rows.iter().enumerate() {
            let Row::Post(id) = *row else { continue };
            if rows.contains(row) {
                self.leaving.remove(&id);
                continue;
            }
            rows.insert(at.min(rows.len() - 1), *row);
            if self.leaving.insert(id) {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(FOLDS).await;
                    this.update(cx, |this, cx| this.forget(id, cx))
                })
                .detach();
            }
        }
        if rows == self.rows {
            return;
        }
        let is_near = self.list.logical_scroll_top().item_ix == 0;
        let first = self.rows.iter().find_map(|row| match row {
            Row::Post(id) => rows.iter().position(|row| *row == Row::Post(*id)),
            _ => None,
        });
        for (at, row) in rows.iter().enumerate() {
            if self.rows.get(at) == Some(row) {
                continue;
            }
            if let Some(from) = self.rows.iter().position(|other| other == row) {
                self.rows.remove(from);
                self.list.splice(from..from + 1, 0);
            } else if let Row::Post(id) = *row
                && had_posts
                && first.is_some_and(|first| at < first)
            {
                if is_near {
                    self.opening.insert(id);
                } else if let Some(post) = posts.iter().find(|post| post.id == id && !post.is_mine) {
                    self.above.push((id, post.author.name.clone()));
                }
            }
            self.rows.insert(at, *row);
            self.list.splice(at..at, 1);
        }
        cx.notify();
    }

    /// Takes a row out that has folded away.
    fn forget(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if !self.leaving.remove(&id) {
            return;
        }
        if let Some(at) = self.rows.iter().position(|row| *row == Row::Post(id)) {
            self.rows.remove(at);
            self.list.splice(at..at + 1, 0);
        }
        self.cards.remove(&id);
        self.above.retain(|(above, _)| *above != id);
        cx.notify();
    }

    fn write_again(
        &mut self,
        card: &Entity<PostCard>,
        _: &WriteAgain,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = card.read(cx).post().id;
        if let Some(draft) = self.outbox.update(cx, |outbox, cx| outbox.take(id, cx)) {
            self.composer.update(cx, |composer, cx| composer.fill(draft, window, cx));
            self.go_up(cx);
        }
    }

    /// Tells the hub that somebody has seen what is new.
    fn tell(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(posts) = self.posts.ready().filter(|posts| posts.unseen > 0) else { return };
        let is_near = self.list.logical_scroll_top().item_ix <= 1;
        if self.is_telling || !is_near || !window.is_window_active() {
            return;
        }
        self.is_telling = true;
        self.new = posts.posts.iter().filter(|post| post.is_new).map(|post| post.id).collect();
        let session = Account::session(cx);
        let answer = online(cx, async move { session.saw_posts().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_telling = false;
                if let (Ok(()), Loaded::Ready(posts)) = (answer, &mut this.posts) {
                    posts.unseen = 0;
                    posts.posts.iter_mut().for_each(|post| post.is_new = false);
                }
                cx.notify();
            })
        })
        .detach();
    }

    // Drawing

    fn row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).copied() else { return div().into_any_element() };
        let inside = match row {
            Row::Composer => div().pt(GAP).child(Card::new().child(self.composer.clone())).into_any_element(),
            Row::Post(id) => {
                let is_opening = self.opening.remove(&id);
                if is_opening {
                    window.request_animation_frame();
                }
                let card = self.cards.get(&id).cloned();
                smooth(("post", id.as_u64_pair().1))
                    .folded(is_opening || self.leaving.contains(&id))
                    .child(div().pt(GAP).children(card))
                    .into_any_element()
            }
            Row::End => self.end(cx),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(24.))
            .child(div().w_full().max_w(WIDTH).child(inside))
            .into_any_element()
    }

    /// What comes after the last post.
    fn end(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let ring = |cx: &App| {
            div().flex().justify_center().py(px(28.)).child(progress_ring("older", px(24.), cx)).into_any_element()
        };
        let posts = match &self.posts {
            Loaded::Ready(posts) => posts,
            Loaded::Loading => return ring(cx),
            Loaded::Failed(words) => {
                let notice = Notice::new(Tone::Critical, "The posts could not be loaded").text(words.clone());
                return div().pt(GAP).child(notice).into_any_element();
            }
        };
        if posts.more {
            if self.asked_with != posts.posts.len() {
                self.asked_with = posts.posts.len();
                self.count.set(self.count.get() + SOME);
                self.fetch.clone()(cx);
            }
            return ring(cx);
        }
        if self.rows.len() > 2 {
            return div().h(px(48.)).into_any_element();
        }
        let style = cx.style();
        let words = "What you write here, everybody at home sees at once. You can show it to the homes of friends too.";
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(64.))
            .pb(px(48.))
            .child(SIGN.size(px(64.)).mb(px(10.)))
            .child(div().text_subtitle(&style).child("Nobody has told anything yet"))
            .child(
                div()
                    .max_w(px(380.))
                    .text_center()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child(words),
            )
            .rise("nothing", 0)
            .into_any_element()
    }

    /// Says that there is something new above.
    fn news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = match self.above.as_slice() {
            [] => return None,
            [(_, name)] => format!("New from {name}"),
            many => format!("{} new posts", many.len()),
        };
        let style = cx.style();
        let c = &style.colors;
        let button = div()
            .id("news")
            .role(Role::Button)
            .occlude()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .pl(px(12.))
            .pr(px(16.))
            .rounded_full()
            .bg(c.accent)
            .shadow_lg()
            .cursor_pointer()
            .hover(|this| this.bg(c.accent_hover))
            .active(|this| this.bg(c.accent_pressed))
            .text_strong(&style)
            .text_color(c.on_accent)
            .on_click(cx.listener(|this, _, _, cx| this.go_up(cx)))
            .child(Icon::Up.size(px(14.)).plain().text_color(c.on_accent))
            .child(words);
        let place = div().absolute().top(px(14.)).left_0().right_0().flex().justify_center();
        Some(place.child(button.rise("news", 0)).into_any_element())
    }
}

impl Render for Feed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rise(window, cx);
        self.tell(window, cx);
        if self.list.logical_scroll_top().item_ix == 0 {
            self.above.clear();
        }
        let rows = cx.processor(|this, index, window, cx| this.row(index, window, cx));
        let glow = cx.style().colors.selected;
        let body = div()
            .id("posts")
            .relative()
            .size_full()
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| {
                this.composer.update(cx, |composer, cx| composer.add_dragged(files, window, cx));
                this.go_up(cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let sources = paths.paths().iter().cloned().map(Source::File).collect();
                this.composer.update(cx, |composer, cx| composer.add(sources, window, cx));
                this.go_up(cx);
            }))
            .child(list(self.list.clone(), rows).size_full())
            .children(self.news(cx));
        screen(Toolbar::new("Posts"), body, cx)
    }
}
