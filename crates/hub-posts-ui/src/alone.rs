//! One post in a window of its own, such as after somebody clicked on a notification.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window, div, px};
use hub_app::{Loaded, Thing, on_change, show};
use hub_client::protocol::Post;
use hub_ui::{ActiveStyle, StyledText, Toolbar, screen};
use uuid::Uuid;

use crate::{POSTS, SIGN, TOPICS, card::PostCard, feed::WIDTH};

pub fn thing(post: &str, _: &mut App) -> Option<Thing> {
    let post: Uuid = post.parse().ok()?;
    let key = format!("{}:{post}", POSTS.id);
    Some(Thing::new(key, "Post", SIGN, (720., 760.), move |_, cx| cx.new(|cx| Alone::new(post, cx))))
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
        let title = post.as_ref().map_or("Post".into(), |post| format!("From {}", post.author.name));
        let card = self.card.clone();
        let inside = self.post.show(cx, |post| -> AnyElement {
            match (post, card) {
                (Some(_), Some(card)) => card.into_any_element(),
                _ => div()
                    .pt(px(80.))
                    .text_center()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child("This post is gone. Somebody has deleted it, or shows it to fewer people.")
                    .into_any_element(),
            }
        });
        let column = div().w_full().max_w(WIDTH).child(inside);
        let body = div()
            .id("post")
            .size_full()
            .overflow_y_scroll()
            .child(div().w_full().flex().justify_center().px(px(24.)).py(px(16.)).child(column));
        screen(Toolbar::new(title), body, cx)
    }
}
