//! Work in a folder: the way to it, and things to ask for in a new project.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use hub_client::protocol::ai::Computer;
use hub_ui::{Button, Icon};
use hub_views::conversation::begin::{STARTERS_IN_EMPTY_FOLDER, STARTERS_IN_FOLDER};

use crate::{hands, page::Page, workplace::Workplace};

impl Page {
    /// Shows the folder itself.
    pub(crate) fn folder_button(&self, cx: &Context<Self>) -> Option<Button> {
        let computer = self.computer(cx).filter(|computer| hands::is_here(computer, cx))?;
        let button = Button::icon_only("show-folder", Icon::Folder, "Show in folder");
        Some(button.on_click(move |_, _, cx| hands::show_folder(&computer, cx)))
    }

    /// Something to begin with, which can be said with a click.
    pub(crate) fn things_to_make(&self, computer: &Computer, cx: &mut Context<Self>) -> AnyElement {
        // Nothing was said about it, so whether there are files decides.
        let ideas = match Workplace::of(computer, cx).is_empty() {
            Some(true) => &STARTERS_IN_EMPTY_FOLDER[..],
            Some(false) => &STARTERS_IN_FOLDER[..],
            None => &[],
        };
        let ideas = ideas.iter().map(|starter| self.idea(starter, cx)).collect::<Vec<_>>();
        div().flex().flex_wrap().gap(px(8.)).children(ideas).into_any_element()
    }
}
