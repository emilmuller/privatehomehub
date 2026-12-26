//! One post: who wrote it and who sees it, what they say, their photos, and what people say about it.

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Window, div, px,
    relative,
};
use hub_app::{
    Account, failure, online,
    words::{ago, capital},
};
use hub_client::{
    Topic,
    protocol::{Post, WallPhoto},
};
use hub_elements_ui::written::Writings;
use hub_files_ui::{Room, Shelf, Shot, show_photos};
use hub_talk_ui::Conversation;
use hub_ui::{
    ActiveStyle, Avatar, Button, Card, Icon, Kind, Link, Picked, RightClickMenu, StyledText, Sure, menu, smooth,
};

use crate::{
    audience::{Friends, in_words},
    composer::Composer,
    outbox::{Leaving, Load, Outbox, State},
};

/// Words that are longer than this stand behind a click.
const LONG: usize = 900;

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
    trouble: Option<SharedString>,
    _changes: Subscription,
}

enum Leaves {
    On(Load),
    Waits,
    Failed(SharedString),
}

/// Somebody wants to write a post differently that could not be sent.
pub struct WriteAgain;

impl EventEmitter<WriteAgain> for PostCard {}

impl PostCard {
    /// One of many.
    pub fn new(post: Post, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let conversation = cx.new(|cx| Conversation::new(window, cx));
        Self::with(post, conversation, cx)
    }

    /// The only one there, with everything that people say about it.
    pub fn alone(post: Post, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let conversation = cx.new(|cx| Conversation::new(window, cx).whole());
        Self { is_unfolded: true, ..Self::with(post, conversation, cx) }
    }

    fn with(post: Post, conversation: Entity<Conversation>, cx: &mut Context<Self>) -> Self {
        // It can be higher now.
        let changes = cx.observe(&conversation, |_, _, cx| cx.notify());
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

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let act = move |cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let (session, id) = (Account::session(cx), this.post.id);
                let answer = online(cx, async move { session.delete_post(id).await });
                this.trouble = None;
                cx.spawn(async move |this, cx| {
                    // Once it is gone, the page hears of it like everybody else.
                    if let Err(error) = answer.await {
                        let _ = this.update(cx, |this, cx| {
                            this.trouble = Some(failure(&error, cx));
                            cx.notify();
                        });
                    }
                })
                .detach();
            });
        };
        let photos = if self.shots.is_empty() { "" } else { " The photos stay in your library." };
        let words = format!("This deletes the post and its comments for everyone.{photos}");
        Sure::ask("Delete this post?", words, "Delete", "Cancel", act, window, cx);
    }

    /// What somebody can do with this post. Only what is about the post itself, so nothing for those of other homes.
    fn deeds(
        &self,
        cx: &Context<Self>,
    ) -> Option<(Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>)> {
        let post = &self.post;
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        if self.leaves.is_some() || post.author.home.is_some() || !(post.is_mine || is_in_charge) {
            return None;
        }
        let edit = post.is_mine.then(|| Picked::from("Edit").icon(Icon::Edit));
        let deletes = usize::from(post.is_mine);
        let options = edit.into_iter().chain([Picked::from("Delete").icon(Icon::Delete)]).collect();
        let this = cx.weak_entity();
        let run = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match index == deletes {
                true => this.delete(window, cx),
                false => Composer::change(this.post.clone(), window, cx),
            });
        };
        Some((options, run))
    }

    // Drawing

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let post = &self.post;
        let when = match (&self.leaves, post.edited) {
            (Some(Leaves::Failed(_) | Leaves::Waits), _) => "not posted yet".to_owned(),
            (_, true) => format!("{} · edited", ago(post.at)),
            _ => ago(post.at),
        };
        let (icon, whom) = match &post.author.home {
            Some(home) => (Icon::Named("homes"), home.clone()),
            None if post.homes.is_empty() => (Icon::Home, in_words(&[])),
            None => (Icon::Named("homes"), in_words(&self.friends.read(cx).names(&post.homes))),
        };
        let more = self.deeds(cx).map(|(options, run)| {
            let button = Button::icon_only("more-button", Icon::More, "More").kind(Kind::Subtle);
            menu("more", button, Anchor::TopRight, options, run)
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
                            .child(icon.size(px(13.)).flex_none().text_color(c.text_secondary))
                            .child(div().min_w_0().truncate().child(whom)),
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
        let ink = cx.style().colors.text;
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
        let photos: std::rc::Rc<[WallPhoto]> = self.post.photos.as_slice().into();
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
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_caption(&style).child(words))
                    .child(
                        div().w_full().h(px(4.)).rounded_full().bg(c.control_border).child(
                            div().h_full().w(relative(share.unwrap_or(1.).max(0.03))).rounded_full().bg(c.accent),
                        ),
                    )
                    .into_any_element()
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

/// The first part of a long text, up to the end of a line or a word.
fn beginning(text: &str) -> Option<String> {
    // What is only a little longer may as well be there.
    if text.chars().count() <= LONG + LONG / 3 {
        return None;
    }
    let cut = text.char_indices().nth(LONG).map_or(text.len(), |(at, _)| at);
    let start = &text[..cut];
    let end = start.rfind('\n').filter(|end| *end > cut / 2).or_else(|| start.rfind(' ')).unwrap_or(cut);
    Some(format!("{}…", start[..end].trim_end()))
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
        let trouble = self.trouble.clone();
        let card = Card::new()
            .child(head)
            .children(words)
            .children(extras)
            .children(photos)
            // Glides from the one to the other when the post has arrived.
            .child(smooth("below").children(leaving).children(talk))
            .child(smooth("trouble").in_gap(px(12.)).children(
                trouble.map(|words| div().text_caption(&style).text_color(style.colors.critical).child(words)),
            ));
        div().when_some(self.deeds(cx), |this, deeds| this.right_click_menu(move |_, _| deeds.clone())).child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_begin() {
        assert_eq!(beginning("Short"), None);
        let long = "word ".repeat(400);
        let start = beginning(&long).unwrap();
        assert!(start.ends_with("word…") && start.chars().count() <= LONG + 1);
        let lines = format!("{}\n{}", "a ".repeat(400).trim(), "b ".repeat(900));
        assert!(beginning(&lines).unwrap().ends_with("a…"));
    }
}
