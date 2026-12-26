//! One post in a window of its own, such as after somebody clicked on a notification.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window, div, px};
use hub_app::{Loaded, Thing, on_change, show};
use hub_client::protocol::{Post, notices};
use hub_ui::{ActiveStyle, Scrolls, StyledText, Toolbar, screen};
use uuid::Uuid;

use crate::{
    POSTS, SIGN, TOPICS,
    card::PostCard,
    feed::WIDTH,
    notes::Notes,
    widget::{self, NEW_NOTE},
};

pub fn thing(post: &str, cx: &mut App) -> Option<Thing> {
    if post == NEW_NOTE {
        return Some(widget::new_note_window());
    }
    let post: Uuid = post.parse().ok()?;
    let key = format!("{}:{post}", POSTS.id);
    // There is less to a note.
    let is_note = Notes::of(cx).read(cx).all().iter().any(|note| note.id == post);
    let (name, size) = if is_note { ("Note", (600., 480.)) } else { ("Post", (720., 760.)) };
    Some(Thing::new(key, name, SIGN, size, move |_, cx| cx.new(|cx| Alone::new(post, cx))))
}

/// How the hub speaks of a post or a note.
pub fn thing_of(post: Uuid) -> notices::Thing {
    notices::Thing::new(notices::ThingKind::Post, post)
}

/// Opens a post of which only the id is known.
pub fn open(post: Uuid, cx: &mut App) {
    if let Some(thing) = thing(&post.to_string(), cx) {
        show(thing, cx);
    }
}

struct Alone {
    /// Nothing if it is gone.
    post: Loaded<Option<Post>>,
    card: Option<Entity<PostCard>>,
}

impl Alone {
    fn new(post: Uuid, cx: &mut Context<Self>) -> Self {
        let fetch = Loaded::fetcher(
            |this: &mut Self| &mut this.post,
            move |session| async move {
                match session.one_post(post).await {
                    Ok(post) => Ok(Some(post)),
                    Err(error) if error.is_not_found() => Ok(None),
                    Err(error) => Err(error),
                }
            },
        );
        fetch(cx);
        on_change(cx, TOPICS, move |_, cx| fetch(cx));
        Self { post: Loaded::Loading, card: None }
    }
}

impl Render for Alone {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let post = self.post.ready().cloned().flatten();
        if let Some(post) = &post {
            let card = self.card.get_or_insert_with(|| cx.new(|cx| PostCard::alone(post.clone(), window, cx)));
            card.update(cx, |card, cx| card.show(post, cx));
        }
        let title = match &post {
            Some(post) if post.note.is_some() => format!("Note from {}", post.author.first_name()),
            Some(post) => format!("From {}", post.author.name),
            None => "Post".into(),
        };
        let card = self.card.clone();
        let inside = self.post.show(cx, |post| -> AnyElement {
            match (post, card) {
                (Some(_), Some(card)) => card.into_any_element(),
                _ => div()
                    .pt(px(80.))
                    .text_center()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child("This was deleted or is no longer shared with you.")
                    .into_any_element(),
            }
        });
        let column = div().w_full().max_w(WIDTH).child(inside);
        let body = div()
            .id("post")
            .size_full()
            .scrolls()
            .child(div().w_full().flex().justify_center().px(px(24.)).py(px(16.)).child(column));
        screen(Toolbar::new(title), body, cx)
    }
}
