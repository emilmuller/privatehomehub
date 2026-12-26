use gpui_kit::prelude::*;
use hub_app::{Section, keep};
use hub_ui::Icon;

use crate::{importer::Importer, page::Bring};

pub const BRING: Section =
    Section::new(hub_app::BRING, "Import", Icon::Named("package"), |_, cx| cx.new(Bring::new).into())
        .setting()
        // What was interrupted goes on by itself.
        .starts(|cx| {
            keep(cx, Importer::new);
        });
