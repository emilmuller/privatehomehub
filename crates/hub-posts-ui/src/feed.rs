//! The page: where somebody writes, under it the notes on the wall, and then everything there is to read, the newest first.
//!
//! Nothing jumps here. A new post glides open for whoever is at the top. For everybody else what they read stays where
//! it is, and a button says that there is something new.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, ExternalPaths, ListAlignment, ListOffset, ListState, Pixels, Role, Subscription,
    Window, div, list, px,
};
use hub_app::{DraggedFiles, Loaded, every_minute, go_to_and, keep_in};
use hub_client::{Source, protocol::Post};
use hub_ui::{
    ActiveStyle, AppIcon, Icon, Notice, PAGE_EDGE, StyledText, Tone, Toolbar, high, motion::Appears, progress_ring,
    screen, smooth, with_bar,
};
use uuid::Uuid;

use crate::{
    POSTS, SIGN,
    card::{PostCard, WriteAgain},
    composer::{Composer, What, Wrote},
    newest::Newest,
    outbox::{BackTo, Outbox},
    wall::{WallView, Wants},
};

/// As wide as is good to read.
pub const WIDTH: Pixels = px(640.);
/// Room between the cards.
const GAP: Pixels = px(16.);
/// As long as something needs to fold away.
const FOLDS: Duration = Duration::from_millis(220);
/// Somebody who is away for less only had a look at something else, such as a photo.
const AWAY: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Composer,
    Wall,
    Post(Uuid),
    End,
}

/// How it goes back to the top.
#[derive(Clone, Copy)]
struct WayUp {
    since: Instant,
    /// When it moved last.
    last: Instant,
}

pub struct Feed {
    newest: Entity<Newest>,
    composer: Entity<Composer>,
    wall: Entity<WallView>,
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
    rises: Option<WayUp>,
    /// Marked as new until somebody goes away and comes back.
    new: HashSet<Uuid>,
    /// When somebody went to another window.
    left: Option<Instant>,
    /// Every post that the hub has had since the page is there.
    known: HashSet<Uuid>,
    /// The first posts are there. What comes from now on glides open.
    is_filled: bool,
    _changes: [Subscription; 7],
}

/// Opens the page where the newest posts are.
pub fn show_newest(cx: &mut App) {
    go_to_and(POSTS.id, |window, cx| Feed::of(window, cx).update(cx, |feed, cx| feed.go_up(cx)), cx);
}

impl Feed {
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        every_minute(cx);
        let composer = cx.new(|cx| Composer::new(window, cx));
        let wall = cx.new(WallView::new);
        let outbox = Outbox::of(cx);
        let newest = cx.new(Newest::new);
        let changes = [
            cx.subscribe(&composer, |this, _, Wrote(draft), cx| {
                this.outbox.update(cx, |outbox, cx| outbox.send(draft.clone(), cx));
                this.go_up(cx);
            }),
            cx.subscribe_in(&wall, window, |this, _, wants, window, cx| match wants {
                Wants::New => this.write(What::Note, window, cx),
                Wants::Again(id) => this.again(*id, window, cx),
            }),
            // It can be higher now.
            cx.observe(&wall, |_, _, cx| cx.notify()),
            cx.observe_in(&outbox, window, |this, _, window, cx| this.arrange(window, cx)),
            // Not in the middle of something else that they write by now. It waits on its card then.
            cx.subscribe_in(&outbox, window, |this, _, BackTo(id), window, cx| {
                if this.composer.read(cx).is_empty(cx) {
                    this.again(*id, window, cx);
                }
            }),
            cx.observe_in(&newest, window, |this, _, window, cx| this.arrange(window, cx)),
            // Whoever comes back knows what was new the last time.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.left = Some(Instant::now());
                } else if this.left.take().is_some_and(|left| left.elapsed() > AWAY) {
                    this.new.clear();
                    this.wall.update(cx, WallView::forget_new);
                    this.arrange(window, cx);
                }
            }),
        ];
        let list = ListState::new(3, ListAlignment::Top, px(800.));
        Self {
            newest,
            composer,
            wall,
            outbox,
            cards: HashMap::new(),
            rows: vec![Row::Composer, Row::Wall, Row::End],
            list,
            opening: HashSet::new(),
            leaving: HashSet::new(),
            above: Vec::new(),
            rises: None,
            new: HashSet::new(),
            left: None,
            known: HashSet::new(),
            is_filled: false,
            _changes: changes,
        }
    }

    /// Goes to where somebody can write.
    pub fn write(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        self.go_up(cx);
        self.composer.update(cx, |composer, cx| composer.turn_into(what, window, cx));
    }

    fn is_at_top(&self) -> bool {
        let ListOffset { item_ix, offset_in_item } = self.list.logical_scroll_top();
        item_ix == 0 && offset_in_item < px(4.)
    }

    fn go_up(&mut self, cx: &mut Context<Self>) {
        if !self.is_at_top() {
            self.rises = Some(WayUp { since: Instant::now(), last: Instant::now() });
        }
        cx.notify();
    }

    /// One step on the way to the top: fast at first, then gently to a stop.
    fn rise(&mut self, window: &Window, cx: &App) {
        const LONGEST: Duration = Duration::from_millis(900);
        let Some(WayUp { since, last }) = self.rises else { return };
        let far = -self.list.scroll_px_offset_for_scrollbar().y;
        if self.is_at_top() || since.elapsed() > LONGEST || cx.reduce_motion() {
            self.rises = None;
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            return;
        }
        // As far on a fast screen as on a slow one.
        let frames = last.elapsed().as_secs_f32().min(0.05) * 60.;
        self.rises = Some(WayUp { since, last: Instant::now() });
        self.list.scroll_by(-(far * (1. - 0.78_f32.powf(frames))).max(px(6. * frames)));
        window.request_animation_frame();
    }

    /// Makes the rows fit what there is now.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.newest.read(cx).posts().ready();
        let (posts, is_filled) = (ready.map(|posts| posts.posts.clone()).unwrap_or_default(), ready.is_some());
        self.known.extend(posts.iter().map(|post| post.id));
        // What the hub had and has no more is gone, although it was sent from here a moment ago.
        let mut leaving = self.outbox.read(cx).posts();
        leaving.retain(|leaving| !self.known.contains(&leaving.draft.id));
        let all: Vec<Post> = leaving.iter().map(|leaving| leaving.as_post(cx)).chain(posts).collect();

        for post in &all {
            self.cards.entry(post.id).or_insert_with(|| {
                let card = cx.new(|cx| PostCard::new(post.clone(), window, cx));
                cx.subscribe_in(&card, window, Self::write_again).detach();
                card
            });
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
        let rows: Vec<Row> = [Row::Composer, Row::Wall].into_iter().chain(posts).chain([Row::End]).collect();
        self.set_rows(rows, &all, cx);
        self.is_filled |= is_filled;
        cx.notify();
    }

    fn set_rows(&mut self, mut rows: Vec<Row>, posts: &[Post], cx: &mut Context<Self>) {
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
        let is_near = self.list.logical_scroll_top().item_ix <= 1;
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
                && self.is_filled
                && first.is_none_or(|first| at < first)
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

    fn write_again(&mut self, card: &Entity<PostCard>, _: &WriteAgain, window: &mut Window, cx: &mut Context<Self>) {
        self.again(card.read(cx).post().id, window, cx);
    }

    /// Lets somebody write something differently that did not reach the hub.
    fn again(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = self.outbox.update(cx, |outbox, cx| outbox.take(id, cx)) {
            self.composer.update(cx, |composer, cx| composer.fill(draft, window, cx));
            self.go_up(cx);
        }
    }

    /// Tells the hub that somebody has seen what is new.
    fn tell(&mut self, window: &Window, cx: &mut Context<Self>) {
        let is_near = self.list.logical_scroll_top().item_ix <= 2;
        let Some(posts) = self.newest.read(cx).posts().ready() else { return };
        if is_near && posts.unseen > 0 && window.is_window_active() {
            self.new.extend(posts.posts.iter().filter(|post| post.is_new).map(|post| post.id));
            self.newest.update(cx, Newest::seen);
        }
    }

    // Drawing

    fn row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).copied() else { return div().into_any_element() };
        let inside = match row {
            Row::Composer => div().pt(GAP).child(self.composer.clone()).into_any_element(),
            Row::Wall => div().pt(GAP).pb(px(4.)).child(self.wall.clone()).into_any_element(),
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
            .px(PAGE_EDGE)
            .child(div().w_full().max_w(WIDTH).child(inside))
            .into_any_element()
    }

    /// What comes after the last post.
    fn end(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let ring = |cx: &App| {
            div().flex().justify_center().py(px(28.)).child(progress_ring("older", px(24.), cx)).into_any_element()
        };
        let posts = match self.newest.read(cx).posts() {
            Loaded::Ready(posts) => posts,
            Loaded::Loading => return ring(cx),
            Loaded::Failed(words) => {
                let notice = Notice::new(Tone::Critical, "Couldn't load posts").text(words.clone());
                return div().pt(GAP).child(notice).into_any_element();
            }
        };
        if posts.more {
            self.newest.update(cx, Newest::more);
            return ring(cx);
        }
        if self.rows.len() > 3 {
            return div().h(high(48.)).into_any_element();
        }
        let style = cx.style();
        let words = "Everyone at home can see your posts. You can also share a post with connected homes.";
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(64.))
            .pb(px(48.))
            .child(div().mb(px(10.)).child(AppIcon::new(SIGN, px(64.))))
            .child(div().text_subtitle(&style).child("No posts yet"))
            .child(
                div()
                    .max_w(px(380.))
                    .text_center()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child(words),
            )
            .appears("nothing")
            .into_any_element()
    }

    /// Says that there is something new above.
    fn news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = match self.above.as_slice() {
            [] => return None,
            [(_, name)] => format!("New post from {name}"),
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
            .h(high(36.))
            .pl(px(12.))
            .pr(px(16.))
            .rounded_full()
            .bg(c.accent_ground)
            .shadow_lg()
            .hover(|this| this.bg(c.accent_hover))
            .active(|this| this.bg(c.accent_pressed))
            .text_strong(&style)
            .text_color(c.on_accent)
            .on_click(cx.listener(|this, _, _, cx| this.go_up(cx)))
            .child(Icon::Up.size(px(14.)).plain().text_color(c.on_accent))
            .child(words);
        let place = div().absolute().top(px(14.)).left_0().right_0().flex().justify_center();
        Some(place.child(button.appears("news")).into_any_element())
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
            .child(with_bar(list(self.list.clone(), rows).size_full(), &self.list))
            .children(self.news(cx));
        screen(Toolbar::new("Posts"), body, cx)
    }
}
