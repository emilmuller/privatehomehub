//! Connected apps: which ones there are, what each may do, and letting new ones in.

mod constellation;
mod decide;
mod glance;
mod look;
mod page;

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_ui::Icon;

pub const CONNECTED_APPS: Section =
    Section::new("apps", "Connected apps", Icon::Link, |window, cx| cx.new(|cx| page::Page::new(window, cx)).into())
        .setting()
        .glance(|_, cx| cx.new(glance::Glance::new).into());
