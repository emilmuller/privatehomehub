//! Hearts and comments, wherever they are shown: under a post, or beside a photo.
//!
//! A [`Conversation`] is what people say about one thing at a time. The page that shows the thing gets it from the hub and
//! passes it on with [`Conversation::hear`]. What somebody does here shows at once, and stays until the hub says the same.
//! A [`Listener`] tells people what others said, wherever they are.

mod listen;

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, Animation, AnimationExt, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, Pixels, Role,
    SharedString, Subscription, Window, canvas, div, point, px,
};
use hub_app::{
    Account, can_restore, failure, half_written, keep_half_written, online,
    words::{ago, capital},
};
use hub_client::{
    Topic,
    protocol::{Comment, Talk, Who, changes::DeletedBy},
};
use hub_elements_ui::written::Writings;
use hub_ui::{
    ActiveStyle, Avatar, Button, Cheer, EmojiPicker, Icon, Link, Nearby, PickedEmoji, Reachable, StyledText, cheer,
    flyout, go_on_with, in_order, motion::pop, smooth, well,
};
use jiff::Timestamp;
use std::{
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};
use uuid::Uuid;

use hub_views::{
    pending::Pending,
    who::{homes_in_words, lovers},
};
pub use listen::Listener;

/// Half as high as the field with one line, so that its ends are round.
const RADIUS: Pixels = px(18.);
/// What a text field leaves free beside and above its words by itself.
const SPACE: (Pixels, Pixels) = (px(10.), px(8.));
/// This many comments stand under a post, and the earlier ones behind a click.
const SHOWN: usize = 3;

/// Draws what belongs to the comment with this id.
type Below = Rc<dyn Fn(Uuid, &App) -> Vec<AnyElement>>;

pub struct Conversation {
    about: Option<Topic>,
    /// What the hub said last.
    talk: Talk,
    pending: Pending,
    /// Next to a photo, where there is nothing else to see.
    is_beside: bool,
    /// No comment is ever behind a click.
    is_whole: bool,
    /// Those behind a click. They are chosen once, so what somebody reads never goes away because others say more.
    earlier: HashSet<Uuid>,
    entry: Entity<TextareaState>,
    writings: Writings,
    /// What stands below a comment, see [`Conversation::with_below`].
    below: Option<Below>,
    /// Made when somebody wants one, because there is a conversation under every post.
    emoji: Option<(Entity<EmojiPicker>, Subscription)>,
    /// Counts how often somebody gave a heart here, which makes it beat.
    beats: usize,
    trouble: Option<SharedString>,
    /// What waits for the field until it is drawn, because only then there is a window.
    begun: Option<SharedString>,
    /// When somebody last had the end of it in front of them.
    seen: Option<Instant>,
    _typing: Subscription,
}

impl Conversation {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        listen::opened(cx.weak_entity(), cx);
        let entry = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true));
        let typing = cx.subscribe_in(&entry, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.say(window, cx),
            InputEvent::Change => {
                this.keep(cx);
                cx.notify();
            }
            _ => cx.notify(),
        });
        Self {
            about: None,
            talk: Talk::default(),
            pending: Pending::default(),
            is_beside: false,
            is_whole: false,
            earlier: HashSet::new(),
            entry,
            writings: Writings::small(),
            below: None,
            emoji: None,
            beats: 0,
            trouble: None,
            begun: None,
            seen: None,
            _typing: typing,
        }
    }

    /// For a place that is all about one thing: every comment is there from the start, and it says which other homes see
    /// them, because nothing else there does.
    pub fn beside(mut self) -> Self {
        self.is_beside = true;
        self.whole()
    }

    /// Shows every comment from the start.
    pub fn whole(mut self) -> Self {
        self.is_whole = true;
        self
    }

    /// For a page that knows more about a comment, such as what the wiki remembers of it. It says when that changes.
    pub fn with_below(mut self, draw: impl Fn(Uuid, &App) -> Vec<AnyElement> + 'static) -> Self {
        self.below = Some(Rc::new(draw));
        self
    }

    /// What people say about a thing, as the hub tells it.
    pub fn hear(&mut self, about: Topic, talk: &Talk, cx: &mut Context<Self>) {
        if self.about != Some(about) {
            self.about = Some(about);
            self.pending = Pending::default();
            (self.beats, self.trouble) = (0, None);
            self.begun = Some(half_written(place(about), cx).unwrap_or_default());
            // One that is hidden behind words as long as itself may as well be there.
            let hidden = match self.is_whole || talk.comments.len() <= SHOWN + 1 {
                true => 0,
                false => talk.comments.len() - SHOWN,
            };
            self.earlier = talk.comments[..hidden].iter().map(|comment| comment.id).collect();
        }
        self.pending.hear(talk, my_id(cx));
        if self.talk != *talk {
            self.talk = talk.clone();
        }
        cx.notify();
    }

    // What there is

    pub fn hearts(&self, cx: &App) -> Vec<Who> {
        self.pending.hearts(&self.talk, &me(cx))
    }

    pub fn is_loved(&self, cx: &App) -> bool {
        let me = my_id(cx);
        self.pending.heart().unwrap_or_else(|| self.talk.is_loved_by(me))
    }

    pub fn count(&self) -> usize {
        self.pending.comments(&self.talk).count()
    }

    // What people do

    /// Gives a heart, or takes it back.
    pub fn love(&mut self, cx: &mut Context<Self>) {
        let Some(about) = self.about else { return };
        let on = !self.is_loved(cx);
        self.beats += usize::from(on);
        self.trouble = None;
        let number = self.pending.set_heart(on);
        let session = Account::session(cx);
        let answer = online(cx, async move { session.set_heart(about, on).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.pending.heart_answered(number, answer.is_ok());
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.entry.update(cx, |entry, cx| entry.focus(window, cx));
    }

    /// Whoever comes back later finds what they have begun to write.
    fn keep(&self, cx: &mut Context<Self>) {
        // Until it is drawn, there are the words about something else in the field.
        if let Some(about) = self.about.filter(|_| self.begun.is_none()) {
            let text = self.entry.read(cx).value();
            keep_half_written(place(about), text, cx);
        }
    }

    fn say(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.entry.read(cx).value().trim().to_owned();
        let Some(about) = self.about.filter(|_| !text.is_empty()) else { return };
        self.entry.update(cx, |entry, cx| entry.set_value("", window, cx));
        self.keep(cx);
        self.trouble = None;
        let id = Uuid::now_v7();
        self.pending.say(Comment {
            id,
            author: me(cx),
            text: text.clone(),
            at: Timestamp::now(),
            removable: true,
            waits: false,
        });
        let session = Account::session(cx);
        let words = text.clone();
        let answer = online(cx, async move { session.add_comment_as(about, id, &words).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            // Nobody has to write it again, also if they look at something else by now.
            if answer.is_err() {
                cx.update(|_, cx| {
                    if half_written(place(about), cx).is_none() {
                        keep_half_written(place(about), text, cx);
                    }
                })?;
            }
            this.update_in(cx, |this, _, cx| {
                this.pending.said(id, answer.is_ok());
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                    if this.about == Some(about) {
                        this.begun = half_written(place(about), cx);
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn take_back(&mut self, comment: Uuid, cx: &mut Context<Self>) {
        let Some(about) = self.about else { return };
        self.pending.take_back(comment);
        self.trouble = None;
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_comment(about, comment).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if let Ok(DeletedBy { change }) = answer {
                cx.update(|cx| can_restore("Comment deleted", change, cx));
            }
            this.update(cx, |this, cx| {
                this.pending.taken_back(comment, answer.is_ok());
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn offer_emoji(&mut self, is_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.emoji = is_open.then(|| {
            let picker = cx.new(|cx| EmojiPicker::new(window, cx));
            let picked = cx.subscribe_in(&picker, window, |this, _, PickedEmoji(emoji), window, cx| {
                this.entry.update(cx, |entry, cx| entry.insert(*emoji, window, cx));
                cx.notify();
            });
            (picker, picked)
        });
        cx.notify();
    }

    // Drawing

    /// Notices that somebody reads what was said last. Rows of a list are also drawn a little outside of the view.
    fn eyes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // The last comment ends this far above the end, because the field is below it.
        const FIELD: Pixels = px(56.);
        let (this, about) = (cx.weak_entity(), self.about);
        let looks = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let last = point(bounds.center().x, (bounds.bottom() - FIELD).max(bounds.top()));
            window.is_window_active() && window.content_mask().bounds.contains(&last)
        };
        let note = move |_: Bounds<Pixels>, is_read: bool, _: &mut Window, cx: &mut App| {
            let Some(about) = about.filter(|_| is_read) else { return };
            let _ = this.update(cx, |this, _| this.seen = Some(Instant::now()));
            listen::read(about.id(), cx);
        };
        canvas(looks, note).absolute().size_full()
    }

    /// The heart with who gave one. All of it can be pressed.
    fn heart(&self, cx: &mut Context<Self>) -> AnyElement {
        const BEAT: Duration = Duration::from_millis(420);
        let style = cx.style();
        let c = &style.colors;
        let hearts = self.hearts(cx);
        let is_loved = self.is_loved(cx);
        let loved = move |size: Pixels| Icon::Loved.size(size).painted();
        let icon = div().flex().flex_none().items_center().justify_center().size(px(20.));
        let icon = match self.beats {
            _ if hearts.is_empty() => {
                icon.child(Icon::Heart.size(px(16.)).plain().text_color(c.text_secondary)).into_any_element()
            }
            0 => icon.child(loved(px(16.))).into_any_element(),
            _ if !is_loved => icon.child(loved(px(16.))).into_any_element(),
            beats => icon
                .with_animation(("beat", beats), Animation::new(BEAT), move |this, t| {
                    this.child(loved(px(16. * pop(t))))
                })
                .into_any_element(),
        };
        let cheers = cheer(Cheer::Hearts, if is_loved { self.beats } else { 0 }, px(20.));
        let icon = div().relative().flex_none().child(icon).children(cheers);
        let words = if hearts.is_empty() { "Like".to_owned() } else { lovers(&hearts, my_id(cx)) };
        div()
            .flex()
            .child(
                div()
                    .id("love")
                    .role(Role::Button)
                    .aria_label(if is_loved { "Unlike" } else { "Like" })
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .min_w_0()
                    .min_h(px(32.))
                    .ml(px(-8.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(style.metrics.control_radius)
                    .hover(|this| this.bg(c.subtle_hover))
                    .active(|this| this.bg(c.subtle_pressed))
                    .reachable(cx)
                    .on_click(cx.listener(|this, _, _, cx| this.love(cx)))
                    .child(icon)
                    .child(div().min_w_0().text_body(&style).text_color(c.text_secondary).child(words)),
            )
            .into_any_element()
    }

    fn comment(&mut self, comment: &Comment, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let Comment { id, author, text, at, removable, waits } = comment;
        let id = *id;
        let when = if *waits { "will be sent when their home is online".to_owned() } else { ago(*at) };
        let when = match &author.home {
            Some(home) => format!("{home} · {when}"),
            None => when,
        };
        let words = self.writings.draw(id.as_u64_pair().1, text, c.text, false, cx);
        let below = self.below.as_ref().map(|draw| {
            let lines = draw(id, cx).into_iter().map(|line| div().pt(px(6.)).child(line));
            smooth("below").children(lines)
        });
        div()
            .id(id)
            .group("comment")
            .flex()
            .gap(px(10.))
            .py(px(7.))
            .child(Avatar::new(author.name.clone()).of(author.id).size(px(30.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x(px(8.))
                            .child(div().text_strong(&style).child(author.name.clone()))
                            .child(div().text_caption(&style).child(capital(&when))),
                    )
                    .child(words)
                    .children(below),
            )
            .when(*removable, |this| {
                let delete = Button::icon_only("delete", Icon::Delete, "Delete")
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| this.take_back(id, cx)));
                this.child(div().flex_none().self_start().child(Nearby::new("tools", "comment").child(delete)))
            })
            .into_any_element()
    }

    fn entry(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_empty = self.entry.read(cx).value().is_empty();
        let has_words = !self.entry.read(cx).value().trim().is_empty();
        let is_focused = self.entry.focus_handle(cx).is_focused(window);
        let text = Textarea::new(&self.entry)
            .appearance(false)
            .bordered(false)
            .aria_label("Comment")
            .text_color(c.text)
            .letters(style.metrics.body);
        // The one of the field has the colors of the app, also where it stands on a photo.
        let placeholder = is_empty.then(|| {
            let place = div().absolute().top(SPACE.1).left(SPACE.0).right_0();
            place.truncate().letters(style.metrics.body).text_color(c.text_tertiary).child("Write a comment")
        });
        let picker = self.emoji.as_ref().map(|(picker, _)| picker.clone());
        let emoji = flyout(
            "emoji",
            Button::icon_only("emoji-button", Icon::Named("react"), "Emoji"),
            Anchor::BottomCenter,
            move |_, _| div().children(picker.clone()),
        )
        .open(self.emoji.is_some())
        .on_open_change(cx.listener(|this, is_open: &bool, window, cx| this.offer_emoji(*is_open, window, cx)));
        div()
            .id("entry")
            .relative()
            .flex_1()
            .min_w_0()
            .rounded(RADIUS)
            .child(well(RADIUS, f32::from(is_focused)))
            .flex()
            .items_end()
            .pl(px(4.))
            .pr(px(3.))
            .cursor_text()
            .text_body(&style)
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .child(div().relative().flex_1().min_w_0().child(text).children(placeholder))
            .child(div().flex_none().pb(px(2.)).text_color(c.text_secondary).child(emoji))
            .child(
                // It keeps its place while there is nothing to send, so that nothing moves when somebody types.
                div().flex_none().pb(px(2.)).when(!has_words, |this| this.opacity(0.35)).child(
                    Button::icon_only("say", Icon::Send, "Send")
                        .disabled(!has_words)
                        .on_click(cx.listener(|this, _, window, cx| this.say(window, cx))),
                ),
            )
            .into_any_element()
    }
}

fn me(cx: &App) -> Who {
    let person = &cx.global::<Account>().me.person;
    Who { id: person.id, name: person.name.clone(), home: None }
}

fn my_id(cx: &App) -> Uuid {
    cx.global::<Account>().me.person.id
}

impl Focusable for Conversation {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.entry.focus_handle(cx)
    }
}

/// Where a comment waits that somebody has begun to write.
fn place(about: Topic) -> String {
    format!("comment:{}", about.id())
}

impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(begun) = self.begun.take().filter(|begun| *begun != self.entry.read(cx).value()) {
            self.entry.update(cx, |entry, cx| go_on_with(begun, entry, window, cx));
        }
        let style = cx.style();
        let c = &style.colors;
        let (earlier, comments): (Vec<Comment>, Vec<Comment>) =
            self.pending.comments(&self.talk).cloned().partition(|comment| self.earlier.contains(&comment.id));
        let earlier = (!earlier.is_empty()).then(|| {
            let words = match earlier.len() {
                1 => "Show 1 earlier comment".to_owned(),
                count => format!("Show {count} earlier comments"),
            };
            let unfold = cx.listener(|this, _: &gpui_kit::ClickEvent, _, cx| {
                this.earlier.clear();
                cx.notify();
            });
            div().flex().py(px(6.)).child(Link::new("earlier", words, unfold))
        });
        let rows: Vec<_> = comments.iter().map(|comment| (comment.id, self.comment(comment, cx))).collect();
        let homes = Some(&self.talk.homes).filter(|homes| self.is_beside && !homes.is_empty());
        let me = me(cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .child(self.eyes(cx))
            .child(self.heart(cx))
            .child(smooth("said").child(smooth("earlier").children(earlier)).child(in_order("comments", px(0.), rows)))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .pt(px(6.))
                    .when(!self.is_beside, |this| {
                        let face = Avatar::new(me.name.clone()).of(me.id).size(px(30.));
                        this.child(div().flex_none().pt(px(3.)).child(face))
                    })
                    .child(self.entry(window, cx)),
            )
            .child(smooth("homes").children(homes.map(|homes| {
                let words = format!("{} can see your comments here.", homes_in_words(homes));
                div().pt(px(8.)).text_caption(&style).child(words)
            })))
            .child(
                smooth("trouble").children(
                    self.trouble
                        .clone()
                        .map(|words| div().pt(px(8.)).text_caption(&style).text_color(c.critical).child(words)),
                ),
            )
    }
}
