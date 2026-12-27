//! The page with posts: what the family and friends tell each other, the newest first, and the wall with notes for home.
//!
//! - [`feed`] is the page. It has a [`composer`] on top, then the [`wall`], and a [`card`] for each post.
//! - A [`note`] looks the same everywhere: on the wall, in the [`widget`] and on Home. [`notes`] has them all, [`ends`] is
//!   about when they are removed, and [`history`] about those that were.
//! - [`outbox`] brings a new post to the hub, with photos that are still on this computer. It is a card from the first
//!   moment.
//! - [`outcomes`] knows what the hub made of them by itself, which stands below their words.
//! - [`alone`] shows one post in a window of its own, and [`news`] tells about new ones.

mod alone;
mod audience;
mod card;
mod composer;
mod ends;
mod feed;
mod history;
mod newest;
mod news;
mod note;
mod notes;
mod outbox;
mod outcomes;
mod wall;
mod widget;

use std::rc::Rc;

use hub_app::{Create, Section, Seen};
use hub_client::protocol::{POSTS as CHANGED, TALK, homes::HOMES};
use hub_ui::Icon;

pub use widget::{WallWidget, new_note};

use composer::What;

const SIGN: Icon = Icon::Named("posts");

/// What changes a post, apart from its photos.
const TOPICS: &[&str] = &[CHANGED, TALK, HOMES];

pub const POSTS: Section = Section::new("posts", "Posts", SIGN, |window, cx| feed::Feed::of(window, cx).into())
    .seen(Seen::Each)
    .about("Notes for your home, and news from family and friends")
    .also("wall, feed, news, facebook, nyheter")
    .size(820., 900.)
    .starts(|cx| {
        news::News::of(cx);
        // What was not sent yet when the app locked goes on.
        outbox::Outbox::of(cx);
    })
    .things(alone::thing)
    .opens(|thing, _| {
        let post = thing.is("posts", "post").or_else(|| thing.is("posts", "note"))?;
        Some(Rc::new(move |_, cx| alone::open(post, cx)))
    })
    .creates(
        Create::of("New post", |window, cx| {
            feed::Feed::of(window, cx).update(cx, |feed, cx| feed.write(What::Post, window, cx));
        })
        .also("share something, tell everyone, share pictures with friends, status update, nytt innlegg"),
    )
    .also_creates(&[Create::of("New note", |window, cx| {
        feed::Feed::of(window, cx).update(cx, |feed, cx| feed.write(What::Note, window, cx));
    })
    .also("sticky note, message for everyone at home, note on the fridge, notice board, lapp")]);
