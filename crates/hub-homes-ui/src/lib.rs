//! The screen for the homes of friends that are connected with this one.
//!
//! [`page`] shows them as a [`village`] and lists what each may see, with [`one`] for each of them. [`invite`] makes an
//! invitation, and [`accept`] uses one that somebody sent. [`tell`] notices when a home comes or goes.

mod accept;
mod invite;
mod look;
mod one;
mod page;
mod tell;
mod village;

use hub_app::{Section, keep};
use hub_client::protocol::homes::HOMES;
use hub_ui::Icon;

const TOPICS: &[&str] = &[HOMES];

pub const OTHER_HOMES: Section =
    Section::new("homes", "Homes", Icon::Named("homes"), |window, cx| page::HomesPage::of(window, cx).into())
        .size(980., 800.)
        .starts(|cx| drop(keep(cx, tell::Tell::new)));
