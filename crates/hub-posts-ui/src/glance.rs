//! What Home shows: the last things that others told.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Window, px};
use hub_client::protocol::Post;
use hub_ui::{Avatar, FRONT, Tile, front, glance, two_lines};

use crate::{
    POSTS,
    feed::{show_newest, write_one},
    news::{News, in_short},
};

pub struct Glance {
    news: Entity<News>,
    _changes: Subscription,
}

impl Glance {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let news = News::of(cx);
        let changes = cx.observe(&news, |_, _, cx| cx.notify());
        Self { news, _changes: changes }
    }
}

impl Render for Glance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let posts: Vec<Post> = self.news.read(cx).newest().take(2).cloned().collect();
        let is_new = posts.first().is_some_and(|post| post.is_new);
        let is_empty = posts.is_empty();
        let lines = posts.into_iter().map(|post| -> AnyElement {
            let (id, words, name) = (post.id.as_u64_pair().1, in_short(&post), post.author.name);
            let label = format!("{name}. {words}");
            let face = Avatar::new(name.clone()).of(post.author.id).size(FRONT);
            Tile::new(("post", id), label, |_, _, cx| show_newest(cx))
                .child(two_lines(face, name, words, post.is_new, cx))
                .into_any_element()
        });
        let lines: Vec<AnyElement> = lines.collect();
        glance(if is_new { "New posts" } else { "Posts" }, cx).children(lines).when(is_empty, |this| {
            let picture = front(POSTS.icon.size(px(32.)));
            let words = two_lines(picture, "Write a post", "Share news or photos with your family", false, cx);
            this.child(Tile::new("tell", "Write a post", |_, _, cx| write_one(cx)).child(words))
        })
    }
}
