//! The tools at the top of the page: how the files are shown, and what can be done here and with what is chosen. What is
//! needed all the time has a button, and the last one opens the rest, which is the same as with a right click.

use gpui_kit::{Anchor, App, Context, Window};
use hub_ui::{Button, Icon, Menu, Picked, Toolbar, Tools, menu, wide};
use hub_views::files::{deeds::Deed, order::Column, places::Where};

use super::{
    Explorer,
    deeds::{icon, shortcut},
    habits::View,
    keys::keys,
};
use crate::pick;

/// With less room than this, the menus have what is not needed all the time. The name of the folder needs the room.
const ROOM_FOR_ALL: f32 = 800.;
/// With less than this, the last one has the views as well.
const ROOM_FOR_VIEWS: f32 = 650.;
/// And with less than this, it is the only way to a new folder.
const ROOM_FOR_NEW: f32 = 610.;
/// Then the button to upload something opens its menu.
const ROOM_FOR_CHOICES: f32 = 570.;

const VIEWS: [(&str, &str, Icon); 4] = [
    ("Extra large icons", "Ctrl+Shift+1", Icon::Named("large-icons")),
    ("Large icons", "Ctrl+Shift+2", Icon::Named("large-icons")),
    ("Small icons", "Ctrl+Shift+3", Icon::Named("small-icons")),
    ("Details", "Ctrl+Shift+4", Icon::Named("details")),
];
const SORTS: [(&str, Column); 4] =
    [("Name", Column::Name), ("Added", Column::Added), ("Type", Column::Kind), ("Size", Column::Size)];

impl Explorer {
    pub fn with_tools(&self, toolbar: Toolbar, room: f32, cx: &mut Context<Self>) -> Toolbar {
        let has_room = room >= wide(ROOM_FOR_ALL).as_f32();
        let shows_views = self.here == Where::Trash || room >= wide(ROOM_FOR_VIEWS).as_f32();
        let views = shows_views.then(|| Tools::new().tool(self.view_menu(!has_room, cx)));
        let views = views.map(|views| if has_room { views.tool(self.sort_menu(cx)) } else { views });
        let toolbar = views.into_iter().fold(toolbar, Toolbar::right);
        // While a frame is drawn, they would only flicker.
        let files = if self.lasso.is_some() { Vec::new() } else { self.all_chosen() };
        let able = if files.is_empty() { Vec::new() } else { self.deeds(&files, cx) };
        let button = |deed: Deed, cx: &mut Context<Self>| {
            let (icon, text, shortcut) = (icon(deed), deed.name(), shortcut(deed));
            let files = files.clone();
            // With nothing but these two, there is room to say what they do.
            let button = match self.here {
                Where::Trash => Button::new(text, text),
                _ if shortcut.is_empty() => Button::icon_only(text, icon, text),
                _ => Button::icon_only(text, icon, format!("{text} ({})", keys(shortcut))),
            };
            button
                .disabled(!able.contains(&deed))
                .on_click(cx.listener(move |this, _, window, cx| this.act(deed, &files, window, cx)))
        };
        if self.here == Where::Trash {
            return toolbar.right(button(Deed::Erase, cx)).right(button(Deed::BringBack, cx));
        }
        // Nobody uploads anything into what was found, but the assistant has a place for it.
        let target = self.folders.read(cx).target(&self.here);
        let toolbar = toolbar.right(pick::upload_files(
            self.uploads.clone(),
            target,
            room >= wide(ROOM_FOR_CHOICES).as_f32(),
            cx,
        ));
        let has_new = room >= wide(ROOM_FOR_NEW).as_f32();
        let tools = if has_new { Tools::new().tool(self.new_menu(cx)) } else { Tools::new() };
        let tools = if has_room { tools.tool(button(Deed::Share, cx)).tool(button(Deed::Trash, cx)) } else { tools };
        toolbar.right(tools.tool(self.more_menu(!shows_views, cx)))
    }

    fn new_menu(&self, cx: &mut Context<Self>) -> Menu {
        // Nobody can put anything into what was found, but the button keeps its place.
        let target = self.folders.read(cx).target(&self.here);
        let button = Button::icon_only("add", Icon::Add, "New").disabled(target.is_none());
        let page = cx.weak_entity();
        let options = vec![
            Picked::from("New folder").icon(Icon::Named("folder-add")).keys(keys("Ctrl+Shift+N")),
            Picked::from("New text file").icon(Icon::Notes),
        ];
        let pick = move |index: usize, _: &mut Window, cx: &mut App| match index {
            0 => drop(page.update(cx, |page, cx| page.make_folder(cx))),
            _ => drop(page.update(cx, |page, cx| page.make_text_file(cx))),
        };
        menu("add-menu", button, Anchor::TopLeft, options, pick)
    }

    fn sorts(&self, cx: &App) -> impl Iterator<Item = Picked> + use<> {
        let look = self.look(cx);
        SORTS.into_iter().map(move |(name, column)| {
            let picked = Picked::from(name);
            match look.by {
                Some(by) if by == column => {
                    picked.icon(Icon::Named(if look.down { "sort-down" } else { "sort-up" })).chosen(true)
                }
                _ => picked.icon(Icon::Named("sort")),
            }
        })
    }

    fn sort_menu(&self, cx: &mut Context<Self>) -> Menu {
        let page = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.sort_by(SORTS[index].1, cx));
        };
        let button = Button::icon_only("sort", Icon::Named("sort"), "Sort");
        menu("sort-menu", button, Anchor::TopLeft, self.sorts(cx).collect(), pick)
    }

    /// How the files are shown, and whether there are details of the chosen one beside them.
    fn view_menu(&self, with_sorts: bool, cx: &mut Context<Self>) -> Menu {
        let (now, views, pick) = self.views(with_sorts, cx);
        let button = Button::icon_only("view", VIEWS[now].2, "View");
        menu("view-menu", button, Anchor::TopLeft, views, pick)
    }

    /// Which view it is now, all of them, and what happens when somebody selects one. Without room for a menu of their
    /// own, the ways to sort come after them.
    fn views(
        &self,
        with_sorts: bool,
        cx: &mut Context<Self>,
    ) -> (usize, Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + use<>) {
        let look = self.look(cx);
        let now = View::ALL.iter().position(|view| *view == look.view).unwrap_or(1);
        let views = VIEWS.into_iter().enumerate().map(|(index, (name, shortcut, icon))| {
            Picked::from(name).icon(icon).keys(keys(shortcut)).chosen(index == now)
        });
        let aside = Picked::from("Details pane")
            .icon(Icon::Named("preview-pane"))
            .keys(keys("Alt+P"))
            .chosen(self.habits.read(cx).aside())
            .divided();
        let mut options: Vec<Picked> = views.chain([aside]).collect();
        let before = options.len();
        if with_sorts {
            let mut sorts = self.sorts(cx);
            options.extend(sorts.next().map(|first| first.heading("Sort by")));
            options.extend(sorts);
        }
        let page = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let sort = index.checked_sub(before).and_then(|sort| SORTS.get(sort));
            let _ = page.update(cx, |page, cx| match (View::ALL.get(index), sort) {
                (Some(view), _) => page.look_as(*view, cx),
                (None, Some((_, column))) => page.sort_by(*column, cx),
                (None, None) => page.turn_aside(cx),
            });
        };
        (now, options, pick)
    }

    fn more_menu(&self, with_views: bool, cx: &mut Context<Self>) -> Menu {
        let (mut options, pick) = match self.chosen.is_empty() {
            true => self.offers_of_nothing(cx),
            false => self.offers_of_chosen(cx),
        };
        let before = options.len();
        let (_, mut views, look_as) = self.views(true, cx);
        if with_views {
            views[0] = views[0].clone().heading("View");
            options.extend(views);
        }
        let button = Button::icon_only("more", Icon::More, "More");
        menu("more-menu", button, Anchor::TopRight, options, move |index, window, cx| match index.checked_sub(before) {
            Some(view) => look_as(view, window, cx),
            None => pick(index, window, cx),
        })
    }
}
