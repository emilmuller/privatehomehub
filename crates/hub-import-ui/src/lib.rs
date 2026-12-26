//! The page where people bring their old life along. `hub-import` does the work with files, on this computer, and the hub
//! itself stays connected to other systems.

mod connect;
mod found;
mod guide;
mod importer;
mod page;

pub use connect::PhotoSources;
use gpui_kit::prelude::*;
use hub_app::{Section, Seen, keep};
use hub_client::protocol::Audience;
use hub_ui::Icon;

use importer::Importer;

pub const BRING: Section =
    Section::new(hub_app::BRING, "Import", Icon::Named("package"), |_, cx| cx.new(page::Bring::new).into())
        .seen(Seen::By(Audience::Private, &[(Icon::Edit, "What you import is private until you share it.")]))
        .setting()
        // What was interrupted goes on by itself.
        .starts(|cx| {
            keep(cx, Importer::new);
        });
