//! The page with posts: what the family and friends tell each other, the newest first.
//!
//! - [`feed`] is the page. It has a [`composer`] on top, and a [`card`] for each post.
//! - [`outbox`] brings a new post to the hub, with photos that are still on this computer. It is a card from the first
//!   moment.
//! - [`alone`] shows one post in a window of its own, [`news`] tells about new ones, and [`glance`] is for Home.

mod alone;
mod audience;
mod card;
mod composer;
mod feed;
mod glance;
mod newest;
mod news;
mod outbox;

use std::rc::Rc;

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_client::protocol::{POSTS as CHANGED, TALK, homes::HOMES};
use hub_ui::Icon;

const SIGN: Icon = Icon::Named("posts");

/// What changes a post, apart from its photos.
const TOPICS: &[&str] = &[CHANGED, TALK, HOMES];

pub const POSTS: Section = Section::new("posts", "Posts", SIGN, |window, cx| feed::Feed::of(window, cx).into())
    .size(820., 900.)
    .glance_in_room(|_, cx| cx.new(glance::Glance::new).into())
    .starts(|cx| {
        news::News::of(cx);
        // What was not sent yet when the app locked goes on.
        outbox::Outbox::of(cx);
    })
    .things(alone::thing)
    .opens(|thing, _| {
        let post = thing.is("posts", "post")?;
        Some(Rc::new(move |_, cx| alone::open(post, cx)))
    })
    .creates("New post", |window, cx| {
        feed::Feed::of(window, cx).update(cx, |feed, cx| feed.write(window, cx));
    });
