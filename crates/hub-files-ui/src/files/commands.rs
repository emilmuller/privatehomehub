//! The row below the path: what can be done here and with what is chosen, and how it is shown. Each of them always has the
//! same place, so that nobody has to look for it.

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Div, Window, div, px};
use hub_client::protocol::Audience;
use hub_ui::{ActiveStyle, Button, Icon, Kind, Picked, high, menu, page_width};

use super::{Explorer, deeds::Deed, habits::View, keys::keys, order::Column, places::Where, spans};
use crate::pick::{self, Wanted};

/// With less room than this, there are no words on what is not about the files that are chosen.
const ROOM_FOR_WORDS: f32 = 720.;
/// With less, what the keys and the menu of a file do as well is left to them.
const ROOM_FOR_ALL: f32 = 480.;

const VIEWS: [(&str, &str, Icon); 4] = [
    ("Extra large icons", "Ctrl+Shift+1", Icon::Named("large-icons")),
    ("Large icons", "Ctrl+Shift+2", Icon::Named("large-icons")),
    ("Small icons", "Ctrl+Shift+3", Icon::Named("small-icons")),
    ("Details", "Ctrl+Shift+4", Icon::Named("details")),
];
const SORTS: [(&str, Column); 4] =
    [("Name", Column::Name), ("Added", Column::Added), ("Type", Column::Kind), ("Size", Column::Size)];

impl Explorer {
    pub fn commands(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let room = if spans(cx) { page_width(window, cx).as_f32() } else { self.whole_room(window, cx) };
        let has_words = room >= ROOM_FOR_WORDS;
        let line = || div().flex_none().w(px(1.)).h(px(18.)).mx(px(6.)).bg(style.colors.divider);
        let is_trash = self.here == Where::Trash;
        // It has no room in a narrow window.
        let aside = self.can_have_aside(window, cx).then(|| {
            let name = format!("Details pane ({})", keys("Alt+P"));
            let icon = Icon::Named("preview-pane");
            let aside = match has_words {
                true => Button::new("aside-button", "Details").icon(icon).kind(Kind::Subtle),
                false => Button::icon_only("aside-button", icon, name),
            };
            aside.selected(self.habits.read(cx).aside()).on_click(cx.listener(|this, _, _, cx| this.turn_aside(cx)))
        });
        div()
            .flex()
            .flex_none()
            .w_full()
            .h(high(42.))
            .px(px(8.))
            .pb(px(4.))
            .gap(px(2.))
            .items_center()
            .border_b_1()
            .border_color(style.colors.divider)
            .when(!is_trash, |this| this.child(self.new_menu(has_words, cx)).child(line()))
            .children(self.for_chosen(room, cx))
            .child(line())
            .child(self.sort_menu(has_words, cx))
            .child(self.view_menu(has_words, cx))
            .child(div().flex_1())
            .children(aside)
    }

    /// What can be done with what is chosen. All of it is always there, and waits until something is.
    fn for_chosen(&self, room: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // While a frame is drawn, it would only flicker.
        let files = if self.lasso.is_some() { Vec::new() } else { self.all_chosen() };
        let able = if files.is_empty() { Vec::new() } else { self.deeds(&files, cx) };
        let target = self.folders.read(cx).target(&self.here);
        let is_shared = files.iter().any(|file| file.space == Audience::Home);
        let deeds: &[Deed] = match (&self.here, room < ROOM_FOR_ALL) {
            (Where::Trash, _) => &[Deed::BringBack, Deed::Erase],
            (_, true) => &[Deed::Rename, Deed::Share, Deed::Save, Deed::Trash],
            _ => &[Deed::Cut, Deed::Copy, Deed::Paste, Deed::Rename, Deed::Share, Deed::Save, Deed::Trash],
        };
        let button = |deed: &Deed| {
            let (deed, files) = (*deed, files.clone());
            let (icon, text, shortcut) = deed.looks();
            // With nothing but these two, there is room to say what they do.
            let button = match self.here {
                Where::Trash => Button::new(text, text).icon(icon).kind(Kind::Subtle),
                // To take it away from the others again is in the menu of a file, where nobody does it by mistake.
                _ if deed == Deed::Share && is_shared => {
                    Button::icon_only(text, icon, "Everyone at home can already see this")
                }
                _ if deed == Deed::Paste => Button::icon_only(text, icon, format!("Paste ({})", keys("Ctrl+V"))),
                _ if shortcut.is_empty() => Button::icon_only(text, icon, text),
                _ => Button::icon_only(text, icon, format!("{text} ({})", keys(shortcut))),
            };
            // Here it is about the folder that is shown.
            if deed == Deed::Paste {
                let paste = cx.listener(move |this, _, _, cx| {
                    if let Some(target) = target {
                        this.paste(target, cx);
                    }
                });
                return button.disabled(target.is_none() || !self.has_held).on_click(paste).into_any_element();
            }
            button
                .disabled(!able.contains(&deed))
                .on_click(cx.listener(move |this, _, window, cx| this.act(deed, &files, window, cx)))
                .into_any_element()
        };
        deeds.iter().map(button).collect()
    }

    fn new_menu(&self, has_words: bool, cx: &mut Context<Self>) -> AnyElement {
        let button = match has_words {
            true => Button::new("add", "New").icon(Icon::Add).kind(Kind::Subtle).opens_menu(),
            false => Button::icon_only("add", Icon::Add, "New"),
        };
        // Nobody can put anything into what was found, but the button keeps its place.
        let Some(target) = self.folders.read(cx).target(&self.here) else {
            return button.disabled(true).into_any_element();
        };
        let (uploads, page) = (self.uploads.clone(), cx.weak_entity());
        let options = vec![
            Picked::from("New folder").icon(Icon::Named("folder-add")).keys(keys("Ctrl+Shift+N")),
            Picked::from("New note").icon(Icon::Notes),
            Picked::from("Upload files").icon(Icon::File).divided(),
            Picked::from("Upload folder").icon(Icon::Upload),
        ];
        let pick = move |index: usize, window: &mut Window, cx: &mut App| match index {
            0 => drop(page.update(cx, |page, cx| page.make_folder(cx))),
            1 => drop(page.update(cx, |page, cx| page.make_note(cx))),
            2 => pick::ask_for(uploads.clone(), target, Wanted::Files, window, cx),
            _ => pick::ask_for(uploads.clone(), target, Wanted::Folder, window, cx),
        };
        menu("add-menu", button, Anchor::TopLeft, options, pick).into_any_element()
    }

    fn sort_menu(&self, has_words: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look(cx);
        let options = SORTS.into_iter().map(|(name, column)| {
            let picked = Picked::from(name);
            match look.by {
                Some(by) if by == column => {
                    picked.icon(Icon::Named(if look.down { "sort-down" } else { "sort-up" })).chosen(true)
                }
                _ => picked.icon(Icon::Named("sort")),
            }
        });
        let page = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.sort_by(SORTS[index].1, cx));
        };
        let button = match has_words {
            true => Button::new("sort", "Sort").icon(Icon::Named("sort")).kind(Kind::Subtle).opens_menu(),
            false => Button::icon_only("sort", Icon::Named("sort"), "Sort"),
        };
        menu("sort-menu", button, Anchor::TopLeft, options.collect(), pick).into_any_element()
    }

    fn view_menu(&self, has_words: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look(cx);
        let now = View::ALL.iter().position(|view| *view == look.view).unwrap_or(1);
        let options = VIEWS.into_iter().enumerate().map(|(index, (name, shortcut, icon))| {
            Picked::from(name).icon(icon).keys(keys(shortcut)).chosen(index == now)
        });
        let page = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.look_as(View::ALL[index], cx));
        };
        let button = match has_words {
            true => Button::new("view", "View").icon(VIEWS[now].2).kind(Kind::Subtle).opens_menu(),
            false => Button::icon_only("view", VIEWS[now].2, "View"),
        };
        menu("view-menu", button, Anchor::TopLeft, options.collect(), pick).into_any_element()
    }
}
