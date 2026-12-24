//! What Home shows: the last things that others told.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, FontWeight, Subscription, Window, div, px};
use hub_client::protocol::Post;
use hub_ui::{ActiveStyle, Avatar, StyledText, Tile, glance};

use crate::{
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
        let style = cx.style();
        let c = &style.colors;
        let posts: Vec<Post> = self.news.read(cx).newest().take(2).cloned().collect();
        let is_new = posts.first().is_some_and(|post| post.is_new);
        let is_empty = posts.is_empty();
        let lines = posts.into_iter().map(|post| -> AnyElement {
            let (id, words, name) = (post.id.as_u64_pair().1, in_short(&post), post.author.name);
            let label = format!("{name}. {words}");
            Tile::new(("post", id), label, |_, _, cx| show_newest(cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(Avatar::new(name.clone()).of(post.author.id).size(px(36.)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_body(&style)
                                        .when(post.is_new, |this| this.font_weight(FontWeight::SEMIBOLD))
                                        .truncate()
                                        .child(name),
                                )
                                .child(div().text_body(&style).text_color(c.text_secondary).truncate().child(words)),
                        ),
                )
                .into_any_element()
        });
        let lines: Vec<AnyElement> = lines.collect();
        glance(if is_new { "New posts" } else { "Posts" }, cx).children(lines).when(is_empty, |this| {
            this.child(
                Tile::new("tell", "Write a post", |_, _, cx| write_one(cx))
                    .child(div().text_body(&style).child("Write a post"))
                    .child(
                        div()
                            .text_body(&style)
                            .text_color(c.text_secondary)
                            .child("Share news or photos with your family"),
                    ),
            )
        })
    }
}
