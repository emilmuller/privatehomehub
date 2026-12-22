//! Connected apps: which ones there are, what each may do, and letting new ones in.

mod decide;
mod look;
mod page;

use gpui_kit::prelude::*;
use hub_app::Section;
use hub_ui::Icon;

pub const CONNECTED_APPS: Section = Section {
    id: "apps",
    name: "Connected apps",
    icon: Icon::Link,
    owner_only: false,
    open: |window, cx| cx.new(|cx| page::Page::new(window, cx)).into(),
};
