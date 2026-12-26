//! One post: who wrote it and who sees it, what they say, their photos, and what people say about it. A note that somebody
//! opened is the same in its color, and says when it is removed and why then.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Window, div, px,
    relative,
};
use hub_app::{
    AccessChip, Account, can_restore, did_not_work, failure, online, seen_by, seen_by_icon,
    tint::Tint,
    words::{ago, and, capital},
};
use hub_client::{
    Topic,
    protocol::{Audience, ChangeNote, Note, NoteEnd, NoteStays, Post, WallPhoto, changes::DeletedBy, search::Named},
};
use hub_day_ui::{Today, offered, offered_about};
use hub_elements_ui::written::Writings;
use hub_files_ui::{Room, Shelf, Shot, show_photos};
use hub_talk_ui::Conversation;
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Icon, Kind, Link, Picked, RightClickMenu, StyledText, Sure, menu, region, smooth,
};
use hub_views::{
    notes::{Ends, beginning, end_in_words, is_brief, plain},
    who::homes_that_see,
};
use jiff::ZonedDateTime;

use crate::{
    alone::thing_of,
    audience::Friends,
    composer::Composer,
    ends,
    notes::Notes,
    outbox::{Leaving, Load, Outbox, State},
    outcomes::Outcomes,
    wall,
};

type Run = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What people say about a post, and below each comment what the wiki remembers of it.
fn conversation(window: &mut Window, cx: &mut Context<Conversation>) -> Conversation {
    let outcomes = Outcomes::of(cx);
    Conversation::new(window, cx).with_below(move |comment, cx| Outcomes::below(&outcomes, comment, cx))
}

/// What somebody can do with a post from its menu.
#[derive(Clone, Copy)]
enum Deed {
    Edit,
    AddToWall,
    Delete,
}

pub struct PostCard {
    post: Post,
    shots: Vec<Shot>,
    /// What happens with it, as long as the hub does not have it.
    leaves: Option<Leaves>,
    /// It came since somebody last looked.
    is_new: bool,
    is_unfolded: bool,
    writings: Writings,
    shelf: Shelf,
    friends: Entity<Friends>,
    conversation: Entity<Conversation>,
    /// Knows what the assistant offers to do about it.
    today: Entity<Today>,
    /// Knows what the hub made of it by itself.
    outcomes: Entity<Outcomes>,
    trouble: Option<SharedString>,
    _changes: [Subscription; 3],
}

enum Leaves {
    On(Load),
    Checks,
    Held,
    Waits,
    Failed(SharedString),
}

/// Somebody wants to write a post differently that could not be sent.
pub struct WriteAgain;

impl EventEmitter<WriteAgain> for PostCard {}

impl PostCard {
    /// One of many.
    pub fn new(post: Post, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let conversation = cx.new(|cx| conversation(window, cx));
        Self::with(post, conversation, cx)
    }

    /// The only one there, with everything that people say about it.
    pub fn alone(post: Post, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let conversation = cx.new(|cx| conversation(window, cx).whole());
        Self { is_unfolded: true, ..Self::with(post, conversation, cx) }
    }

    fn with(post: Post, conversation: Entity<Conversation>, cx: &mut Context<Self>) -> Self {
        // It can be higher now.
        let today = Today::of(cx);
        let outcomes = Outcomes::of(cx);
        let talk = conversation.downgrade();
        let changes = [
            cx.observe(&conversation, |_, _, cx| cx.notify()),
            cx.observe(&today, |_, _, cx| cx.notify()),
            cx.observe(&outcomes, move |_, _, cx| {
                let _ = talk.update(cx, |_, cx| cx.notify());
                cx.notify();
            }),
        ];
        let friends = Friends::of(cx);
        cx.observe(&friends, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            shots: Vec::new(),
            leaves: None,
            is_new: false,
            is_unfolded: false,
            writings: Writings::default(),
            shelf: Shelf::new(cx),
            friends,
            conversation,
            today,
            outcomes,
            trouble: None,
            post,
            _changes: changes,
        };
        this.set(this.post.clone(), cx);
        this
    }

    /// The post as the hub knows it.
    pub fn show(&mut self, post: &Post, cx: &mut Context<Self>) {
        if self.post != *post || self.leaves.is_some() {
            self.leaves = None;
            self.set(post.clone(), cx);
        }
    }

    fn set(&mut self, post: Post, cx: &mut Context<Self>) {
        self.shots = post.photos.iter().cloned().map(Shot::Hub).collect();
        self.conversation.update(cx, |conversation, cx| conversation.hear(Topic::Post(post.id), &post.talk, cx));
        self.post = post;
        cx.notify();
    }

    /// The same while it is on its way.
    pub fn show_leaving(&mut self, leaving: &Leaving, cx: &mut Context<Self>) {
        self.leaves = match &leaving.state {
            State::Arrived(post) => return self.show(post, cx),
            State::Leaves(load) => Some(Leaves::On(load.clone())),
            State::Checks => Some(Leaves::Checks),
            State::Held => Some(Leaves::Held),
            State::Waits => Some(Leaves::Waits),
            State::Failed(words) => Some(Leaves::Failed(words.clone())),
        };
        self.shots.clone_from(&leaving.draft.shots);
        cx.notify();
    }

    pub fn mark_new(&mut self, is_new: bool, cx: &mut Context<Self>) {
        if self.is_new != is_new {
            self.is_new = is_new;
            cx.notify();
        }
    }

    pub fn post(&self) -> &Post {
        &self.post
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let (session, id) = (Account::session(cx), self.post.id);
        let answer = online(cx, async move { session.delete_post(id).await });
        self.trouble = None;
        cx.spawn(async move |this, cx| {
            // Once it is gone, the page hears of it like everybody else.
            match answer.await {
                Ok(DeletedBy { change }) => cx.update(|cx| can_restore("Post deleted", change, cx)),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.trouble = Some(failure(&error, cx));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// What somebody can do with this post. Only what is about the post itself, so nothing for those of other homes.
    fn deeds(&self, cx: &Context<Self>) -> Option<(Vec<Picked>, Run)> {
        let post = &self.post;
        if let Some(note) = &post.note {
            let (options, run) = wall::deeds(post, false);
            return note.removed_at.is_none().then(|| (options, Rc::new(run) as Run));
        }
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        if self.leaves.is_some() || post.author.home.is_some() || !(post.is_mine || is_in_charge) {
            return None;
        }
        let (mut options, mut deeds) = (Vec::new(), Vec::new());
        let mut offer = |option: Picked, icon: Icon, deed| {
            options.push(option.icon(icon));
            deeds.push(deed);
        };
        if post.is_mine {
            offer(Picked::from("Edit"), Icon::Edit, Deed::Edit);
        }
        // Everyone at home sees the wall, which is not what somebody chose for a group.
        if post.is_mine && post.audience == Audience::Home {
            offer(Picked::from("Add to wall"), Icon::Named("pin"), Deed::AddToWall);
        }
        offer(Picked::from("Delete"), Icon::Delete, Deed::Delete);
        let this = cx.weak_entity();
        let run = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match deeds[index] {
                Deed::Edit => Composer::change(this.post.clone(), window, cx),
                Deed::AddToWall => this.add_to_wall(window, cx),
                Deed::Delete => this.delete(cx),
            });
        };
        Some((options, Rc::new(run)))
    }

    /// Makes a note of it. Other homes that see it lose it with that.
    fn add_to_wall(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.post.id;
        let act = move |cx: &mut App| {
            let session = Account::session(cx);
            let answer = online(cx, async move { session.put_on_wall(id).await });
            cx.spawn(async move |cx| {
                if let Err(error) = answer.await {
                    cx.update(|cx| did_not_work("Couldn't add the post to the wall.", &error, cx));
                }
            })
            .detach();
        };
        let others = and(&self.friends.read(cx).names(&self.post.homes));
        let also = others.map(|homes| format!(" {homes} won't see it anymore.")).unwrap_or_default();
        let words = format!("The post becomes a note on the wall that only people in your home can see.{also}");
        Sure::ask("Add this post to the wall?", words, "Add to wall", "Cancel", act, window, cx);
    }

    /// When a note is removed, and why then. Whoever wrote it can choose another time.
    fn end(&self, note: &Note, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = self.post.id;
        let ask = move |session: hub_client::Session, stays: NoteStays| async move {
            let change = ChangeNote { stays: Some(stays), ..ChangeNote::default() };
            session.change_note(id, &change).await.map(drop)
        };
        let does = |cx: &mut App, answer: gpui_kit::Task<Result<(), hub_client::Error>>, what: &'static str| {
            cx.spawn(async move |cx| {
                if let Err(error) = answer.await {
                    cx.update(|cx| did_not_work(what, &error, cx));
                }
            })
            .detach();
        };
        let (words, button) = match note.removed_at {
            Some(at) => {
                let words = match &note.removed_by {
                    Some(who) => format!("Removed by {} {}", who.first_name(), ago(at)),
                    None => format!("Removed automatically {}", ago(at)),
                };
                let restore = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                    let session = Account::session(cx);
                    let answer = online(cx, async move { session.put_on_wall(id).await.map(drop) });
                    does(cx, answer, "Couldn't restore the note.");
                };
                (words, Some(Button::new("restore", "Restore").small().on_click(restore).into_any_element()))
            }
            None => {
                let has_assistant = Notes::of(cx).read(cx).has_assistant();
                let pick = move |stays: NoteStays, _: &mut Window, cx: &mut App| {
                    let session = Account::session(cx);
                    let answer = online(cx, ask(session, stays));
                    does(cx, answer, "Couldn't change the time.");
                };
                let button = self.post.is_mine.then(|| {
                    let button = Button::new("ends", "Change").small().opens_menu();
                    ends::menu(button, Ends::of_note(note), has_assistant, pick).into_any_element()
                });
                (end_in_words(note, &ZonedDateTime::now(), region()), button)
            }
        };
        let is_removed = note.removed_at.is_some();
        let is_chosen = note.chosen_by == NoteEnd::Assistant && note.until.is_some();
        let why = match (is_removed, note.why.is_empty()) {
            (false, false) => Some(note.why.clone()),
            (false, true) => is_chosen.then(|| "The assistant chose this time".into()),
            (true, _) => None,
        };
        let icon = if is_removed { Icon::History } else { Icon::Named(Ends::of_note(note).icon()) };
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon.size(px(16.)).flex_none().text_color(style.colors.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).child(words))
                    .children(why.map(|why| div().text_caption(&style).child(why))),
            )
            .children(button)
            .into_any_element()
    }

    // Drawing

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let post = &self.post;
        let when = match (&self.leaves, post.edited) {
            (Some(Leaves::Failed(_) | Leaves::Waits | Leaves::Held), _) => "not posted yet".to_owned(),
            (_, true) => format!("{} · edited", ago(post.at)),
            _ => ago(post.at),
        };
        let sign = |icon: Icon, words: String| {
            let icon = icon.size(px(13.)).flex_none().text_color(c.text_secondary);
            div().flex().min_w_0().items_center().gap(px(5.)).child(icon).child(div().min_w_0().truncate().child(words))
        };
        let access = AccessChip::new("access", Named::post(post.id), post.audience);
        let group = (post.audience != Audience::Home).then(|| seen_by(post.audience, cx));
        let whom = match &post.author.home {
            // From where it is says more than that everyone here sees it.
            Some(home) => {
                let from = sign(Icon::Named("homes"), home.clone());
                from.child(div().flex_none().child("·")).child(access.icon_only()).into_any_element()
            }
            None if self.leaves.is_none() => access.plain().into_any_element(),
            // The hub does not know it yet.
            None => {
                let words = homes_that_see(group.as_deref(), &self.friends.read(cx).names(&post.homes));
                let is_out = !post.homes.is_empty();
                sign(if is_out { Icon::Named("homes") } else { seen_by_icon(post.audience) }, words).into_any_element()
            }
        };
        let more = self.deeds(cx).map(|(options, run)| {
            let button = Button::icon_only("more-button", Icon::More, "More").kind(Kind::Subtle);
            menu("more", button, Anchor::TopRight, options, move |index, window, cx| run(index, window, cx))
        });
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(Avatar::new(post.author.name.clone()).of(post.author.id).size(px(42.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().text_strong(&style).child(post.author.name.clone()))
                            .when(self.is_new, |this| {
                                this.child(
                                    div()
                                        .flex_none()
                                        .px(px(7.))
                                        .rounded_full()
                                        .bg(c.selected)
                                        .text_caption(&style)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(c.accent_text)
                                        .child("New"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_caption(&style)
                            .child(div().flex_none().child(format!("{} ·", capital(&when))))
                            .child(whom),
                    ),
            )
            .children(more)
            .into_any_element()
    }

    fn words(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.post.text.clone();
        if text.is_empty() {
            return None;
        }
        let style = cx.style();
        if let Some(note) = self.post.note.as_ref().filter(|_| is_brief(&text)) {
            let words = div().text_title(&style).text_color(Tint::of(&note.color, &style).text).child(plain(&text));
            return Some(words.into_any_element());
        }
        let ink = style.colors.text;
        let start = beginning(&text).filter(|_| !self.is_unfolded);
        let is_cut = start.is_some();
        let id = self.post.id.as_u64_pair().1;
        let words = self.writings.draw(id, start.as_deref().unwrap_or(&text), ink, false, cx);
        let unfold = cx.listener(|this, _: &gpui_kit::ClickEvent, _, cx| {
            this.is_unfolded = true;
            cx.notify();
        });
        let rest = is_cut.then(|| div().flex().pt(px(6.)).child(Link::new("rest", "Read more", unfold)));
        Some(smooth("words").child(words).children(rest).into_any_element())
    }

    /// What else is in a post from a hub that has more features, in the words that came with it.
    fn extras(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let all = self.post.extras.iter().map(|extra| {
            div()
                .px(px(14.))
                .py(px(10.))
                .rounded(style.metrics.control_radius)
                .bg(c.subtle_hover)
                .child(div().text_body(&style).child(extra.text.clone()))
                .child(div().text_caption(&style).text_color(c.text_secondary).child("Not supported by your hub"))
        });
        let all: Vec<_> = all.collect();
        (!all.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(all).into_any_element())
    }

    fn photos(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.shots.is_empty() {
            return None;
        }
        let photos: Rc<[WallPhoto]> = self.post.photos.as_slice().into();
        let open = move |at: usize, _: &mut Window, cx: &mut App| {
            if let Some(photo) = photos.get(at) {
                show_photos(photos.to_vec(), photo.id, cx);
            }
        };
        // Its author can take some of them out later.
        let photos = smooth("photos").child(self.shelf.mosaic(&self.shots, Room::Much, open, window, cx));
        let home = self.post.author.home.as_deref();
        let why = home.and_then(|home| self.shelf.unavailable(&self.post.photos, home, cx));
        let why = why.map(|why| div().pt(px(8.)).text_caption(&cx.style()).child(why));
        Some(photos.child(smooth("offline").children(why)).into_any_element())
    }

    /// How far it is, in place of what people say.
    fn leaving(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let differently = Button::new("change", "Edit post").on_click(cx.listener(|_, _, _, cx| cx.emit(WriteAgain)));
        let goes = |words: String, share: f32| {
            let bar = div().h_full().w(relative(share.max(0.03))).rounded_full().bg(c.accent);
            let bar = div().w_full().h(px(4.)).rounded_full().bg(c.control_border).child(bar);
            div().flex().flex_col().gap(px(8.)).child(div().text_caption(&style).child(words)).child(bar)
        };
        Some(match self.leaves.as_ref()? {
            Leaves::On(load) => {
                let share = load.share();
                if share.is_some() {
                    window.request_animation_frame();
                }
                let words = match (share, load.count()) {
                    (Some(share), 1) if share < 1. => "Uploading photo".to_owned(),
                    (Some(share), count) if share < 1. => format!("Uploading {count} photos"),
                    _ => "Posting".into(),
                };
                goes(words, share.unwrap_or(1.)).into_any_element()
            }
            Leaves::Checks => goes("Checking who can see it".into(), 1.).into_any_element(),
            Leaves::Held => {
                let id = self.post.id;
                let post = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                    Outbox::of(cx).update(cx, |outbox, cx| outbox.send_anyway(id, cx));
                };
                let post = Button::new("post", "Post").primary().on_click(post);
                div().flex().gap(px(8.)).child(post).child(differently).into_any_element()
            }
            Leaves::Waits => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .child("Not posted yet. It will be posted when your hub is back online."),
                )
                .child(div().flex().child(differently))
                .into_any_element(),
            Leaves::Failed(words) => {
                let id = self.post.id;
                let retry = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                    Outbox::of(cx).update(cx, |outbox, cx| outbox.try_again(id, cx));
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_body(&style).text_color(c.critical).child(format!("Not posted. {words}")))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(Button::new("again", "Try again").primary().on_click(retry))
                            .child(differently),
                    )
                    .into_any_element()
            }
        })
    }
}

impl Render for PostCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let head = self.head(cx);
        let words = self.words(cx);
        let extras = self.extras(cx);
        let photos = self.photos(window, cx);
        let leaving = self.leaving(window, cx);
        let talk = leaving.is_none().then(|| self.conversation.clone());
        let offers = offered_about(&self.today, &thing_of(self.post.id), cx);
        let offers: Vec<_> = offers.iter().map(|notice| offered(&self.today, notice, cx)).collect();
        let came = Outcomes::below_post(&self.outcomes, self.post.id, cx);
        let trouble = self.trouble.clone();
        let note = self.post.note.clone();
        let end = note.as_ref().map(|note| self.end(note, cx));
        let paper = note.map(|note| {
            let tint = Tint::of(&note.color, &style);
            let paper = div().absolute().inset_0().rounded(style.metrics.card_radius).bg(tint.soft);
            paper.border_1().border_color(tint.solid.opacity(0.16))
        });
        let card = Card::new()
            .children(paper)
            .child(head)
            .children(words)
            .children(extras)
            .children(photos)
            .children(end)
            .child(smooth("came").in_gap(px(12.)).children(came.into_iter().map(|line| div().pb(px(2.)).child(line))))
            .child(smooth("offers").in_gap(px(12.)).children(offers))
            // Glides from the one to the other when the post has arrived.
            .child(smooth("below").children(leaving).children(talk))
            .child(smooth("trouble").in_gap(px(12.)).children(
                trouble.map(|words| div().text_caption(&style).text_color(style.colors.critical).child(words)),
            ));
        div()
            .when_some(self.deeds(cx), |this, (options, run)| {
                this.right_click_menu(move |_, _| {
                    let run = run.clone();
                    (options.clone(), move |index, window: &mut Window, cx: &mut App| run(index, window, cx))
                })
            })
            .child(card)
    }
}
