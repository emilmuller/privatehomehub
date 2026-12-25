//! The page where people save a copy of everything that is theirs. `hub-export` does the work, on this computer.

mod exporter;
mod page;

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_ui::Icon;

pub const EXPORT: Section =
    Section::new("export", "Export", Icon::Download, |_, cx| cx.new(page::Page::new).into()).setting();
