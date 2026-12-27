//! The homes of friends that are connected with this one. They are a part of the window with the people.
//!
//! [`page`] shows all of them as a [`village`], or what there is to know about [`one`] of them. [`invite`] makes an
//! invitation, and [`accept`] uses one that somebody sent. [`tell`] notices when a home comes or goes.

mod accept;
mod invite;
mod look;
mod one;
mod page;
mod tell;
mod village;

use hub_app::{Section, Seen, keep};
use hub_client::protocol::homes::HOMES;
use hub_ui::Icon;

const TOPICS: &[&str] = &[HOMES];

pub use page::{HomesPage, Wish};

pub const OTHER_HOMES: Section =
    Section::new("homes", "Other homes", Icon::Named("homes"), |window, cx| HomesPage::of(window, cx).into())
        .seen(Seen::Each)
        .unlisted()
        .also("friends, grandparents, neighbors, neighbours, relatives, connect to another family, add friend, venner")
        .within("people", |window, cx| HomesPage::of(window, cx).update(cx, |homes, cx| homes.come_forward(None, cx)))
        .starts(|cx| drop(keep(cx, tell::Tell::new)));
