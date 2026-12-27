//! Files that an answer names. In the chats of a project, a click on `src/main.rs:42` shows that line.

use std::{borrow::Cow, sync::Arc};

use gpui_kit::base::text::Link;
use gpui_kit::component::text::TextView;
use hub_elements_ui::links::{is_safe, open_link};
use hub_views::conversation::places::{FILE, Place, linked};

use crate::{exactly, workplace::Workplace};

/// The text of an answer about this folder, with links to its files.
pub fn with_links<'a>(text: &'a str, folder: &Workplace) -> Cow<'a, str> {
    linked(text, |path| folder.has_file(path))
}

/// Lets a text show the files of this folder.
pub fn with_places(text: TextView, folder: Arc<Workplace>) -> TextView {
    let link = |link: &Link, _: &gpui_kit::App| match () {
        () if is_safe(&link.url) || link.url.starts_with(FILE) => Some(link.clone()),
        () if Place::read(&link.url).is_some() => Some(Link::new(format!("{FILE}{}", link.url))),
        () => None,
    };
    text.link(link).on_link_click(move |address, event, window, cx| {
        match address.strip_prefix(FILE).and_then(Place::read) {
            Some(Place { path, lines }) => exactly::open_file(&folder, &path, lines, window, cx),
            None => open_link(address, event, cx),
        }
    })
}
