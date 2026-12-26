//! The list at the side: what is at hand, and the tree of all folders. Things can be dropped on all of it.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ExternalPaths, MouseButton, MouseDownEvent, Role, SharedString, Stateful,
    Task, Window, div, px,
};
use hub_app::{
    Circles, DraggedFiles, ToShare, add_group, edit_group, faces, go_to, group_face, named_group, open_group, share,
};
use hub_client::protocol::{Audience, Circle, Destination, homes::FILES};
use hub_ui::{
    ActiveStyle, AskName, Branch, Edge, FileIcon, Icon, ListKey, Picked, Scrolls, Side, Tools, branches, fold_arrow,
    home_sign, in_order, open_menu, shortcut, side, side_heading, side_item, side_title,
};
use hub_views::files::{deeds::Deed, places::Where};
use uuid::Uuid;

use super::{Explorer, TREE, places::icon};

const DEEPER: f32 = 14.;

/// Something at the side that somebody can go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Pinned(Uuid),
    To(Where),
}

impl Row {
    fn place(&self) -> Where {
        match self {
            Self::Pinned(id) => Where::Folder(*id),
            Self::To(place) => place.clone(),
        }
    }
}

impl Explorer {
    pub fn tree(&self, window: &Window, cx: &mut Context<Self>) -> Side {
        let folders = self.folders.read(cx);
        let selected = self.selected();
        let mut rows = Vec::new();
        // From the outside in, and only what is open.
        let mut waiting: Vec<_> = folders.tops().rev().map(|top| (top, 0, true)).collect();
        while let Some((place, depth, stays)) = waiting.pop() {
            let inside = folders.inside(&place);
            let open = self.unfolded.contains(&place);
            if open || self.just_folded.has(&place) {
                waiting.extend(inside.iter().rev().map(|id| (Where::Folder(*id), depth + 1, stays && open)));
            }
            rows.push((place, depth, (!inside.is_empty()).then_some(open), stays));
        }
        // A folder that somebody else deleted, or that is not known yet, is left out.
        let pinned = self.habits.read(cx).pinned().iter();
        let pinned: Vec<Uuid> = pinned.filter(|id| folders.get(**id).is_some()).copied().collect();

        let named = |row: Row| {
            let name = SharedString::from(folders.name(&row.place()));
            (row, name)
        };
        let mut all = vec![(Row::To(Where::Recent), "Recent".into())];
        all.extend(pinned.iter().map(|id| named(Row::Pinned(*id))));
        // The keys don't go to what is about to disappear.
        let staying = rows.iter().filter(|(.., stays)| *stays);
        all.extend(staying.map(|(place, ..)| named(Row::To(place.clone()))));
        all.push((Row::To(Where::Trash), "Trash".into()));

        let rows = rows.into_iter().map(|(place, depth, open, _)| {
            let id = SharedString::from(format!("in-{}", place.key()));
            Branch { key: id.into(), line: self.branch(place, depth, open, cx), depth, opens: open }
        });
        let rows = branches("folders", px(1.), rows);
        let pins: Vec<_> = pinned
            .into_iter()
            .map(|pinned| {
                let name = self.folders.read(cx).name(&Where::Folder(pinned));
                let (id, is_here) = (format!("pinned-{pinned}"), selected == Row::Pinned(pinned));
                let item = self.tree_keys.item_with(id, FileIcon::folder(), name, None, is_here, cx);
                (pinned, self.place(item, Row::Pinned(pinned), cx))
            })
            .collect();
        let is_at = |place: Where| selected == Row::To(place);
        let recent = self
            .tree_keys
            .item("recent", Icon::Clock, "Recent", is_at(Where::Recent), cx)
            .on_click(cx.listener(|this, _, window, cx| this.go(Where::Recent, window, cx)));
        let photos =
            side_item("photos", Icon::Photos, "Photos", None, false, cx).on_click(|_, _, cx| go_to("photos", cx));
        let c = cx.style().colors.clone();
        let trash = self
            .tree_keys
            .item("trash-place", Icon::Delete, "Trash", is_at(Where::Trash), cx)
            .drag_over::<DraggedFiles>(move |this, _, _, _| {
                this.bg(c.critical_control).text_color(c.on_critical_control)
            })
            .on_drop(cx.listener(|this, dragged: &DraggedFiles, window, cx| {
                this.with_dropped(dragged, window, cx, |this, files, window, cx| {
                    this.act(Deed::Trash, &files, window, cx)
                });
            }))
            .on_click(cx.listener(|this, _, window, cx| this.go(Where::Trash, window, cx)));
        let on_key = cx.listener(Self::on_tree_key);
        let on_key = move |key: ListKey<Row>, window: &mut Window, cx: &mut App| on_key(&key, window, cx);
        let list = self
            .tree_keys
            .over(div(), all, Some(&selected), on_key, cx)
            .id("tree")
            .track_scroll(self.tree_keys.scroll())
            .role(Role::Tree)
            .flex_1()
            .min_h_0()
            .scrolls()
            .flex()
            .flex_col()
            .gap(px(1.))
            .px(px(8.))
            .pb(px(8.))
            .child(recent)
            .child(photos)
            .when(!pins.is_empty(), |this| {
                this.child(side_heading("Pinned", cx)).child(in_order("pinned", px(1.), pins))
            })
            .child(side_heading("Folders", cx))
            .child(rows)
            .child(div().flex_none().h(px(10.)))
            .child(trash);
        let title = side_title("Files", Tools::new(), window, cx);
        let content = div().size_full().flex().flex_col().child(title).child(list);
        side(TREE.0, Edge::Left, TREE.1, content, cx)
    }

    /// The row that says where somebody is, or where they are going.
    fn selected(&self) -> Row {
        let place = self.going.as_ref().map_or(&self.here, |(place, _)| place);
        match place {
            Where::Folder(id) if self.from_pin == Some(*id) => Row::Pinned(*id),
            place => Row::To(place.clone()),
        }
    }

    fn go_to_row(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.from_pin = if let Row::Pinned(id) = row { Some(*id) } else { None };
        self.go(row.place(), window, cx);
        cx.notify();
    }

    fn on_tree_key(&mut self, key: &ListKey<Row>, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            ListKey::Select(row) => self.go_to_row(row, window, cx),
            ListKey::Open(_) => window.focus(&self.focus, cx),
            ListKey::Unfold(Row::To(place)) => {
                let first = self.folders.read(cx).inside(place).first().copied();
                match first {
                    Some(first) if self.unfolded.contains(place) => {
                        self.go_to_row(&Row::To(Where::Folder(first)), window, cx);
                    }
                    Some(_) => drop(self.unfolded.insert(place.clone())),
                    None => {}
                }
            }
            ListKey::Fold(Row::To(place)) if !self.fold(place) => {
                let up = self.folders.read(cx).up(place);
                if let Some(up) = up {
                    self.go_to_row(&Row::To(up), window, cx);
                }
            }
            ListKey::Rename(row) => self.rename_place(&row.place(), window, cx),
            ListKey::Delete(row) => self.trash_place(&row.place(), window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// A folder that somebody may give another name or move to the trash.
    fn own_folder(&self, place: &Where, cx: &App) -> Option<(Uuid, String)> {
        let Where::Folder(id) = place else { return None };
        let folder = self.folders.read(cx).get(*id)?;
        let is_own = folder.home.as_ref().is_none_or(|home| home.can_edit && folder.parent.is_some());
        is_own.then(|| (*id, folder.name.clone()))
    }

    fn rename_place(&self, place: &Where, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, old)) = self.own_folder(place, cx) else { return };
        let (page, now) = (cx.weak_entity(), old.clone());
        let save = move |name: String, cx: &mut App| {
            let _ = page.update(cx, |page, cx| {
                if name != old {
                    page.give_name(id, old.clone(), name, cx);
                }
            });
            Task::ready(Ok(()))
        };
        AskName::new("Rename folder", "Name", "Rename").now(now).ask(save, |(), _, _| {}, window, cx);
    }

    fn trash_place(&mut self, place: &Where, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.own_folder(place, cx) else { return };
        self.with_files([id].into(), window, cx, move |this, files, window, cx| {
            this.act(Deed::Trash, &files, window, cx);
            let folders = this.folders.read(cx);
            let place = Where::Folder(id);
            let up = folders.way_to(&this.here).contains(&place).then(|| folders.up(&place)).flatten();
            if let Some(up) = up {
                this.go(up, window, cx);
            }
        });
    }

    /// Hides what is in a folder. Returns whether it was open.
    fn fold(&mut self, place: &Where) -> bool {
        let was_open = self.unfolded.remove(place);
        if was_open {
            self.just_folded.add(place.clone());
        }
        was_open
    }

    /// One folder of the tree. `open` says whether its insides are shown, if it has any.
    fn branch(&self, place: Where, depth: usize, open: Option<bool>, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.style().colors.clone();
        let is_here = self.selected() == Row::To(place.clone());
        let name = self.folders.read(cx).name(&place);
        let folding = place.clone();
        let arrow = div()
            .id("fold")
            .absolute()
            .left(px(DEEPER * depth as f32))
            .top_0()
            .h_full()
            .w(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .when_some(open, |this, open| {
                this.occlude()
                    .rounded(px(4.))
                    .hover(|this| this.bg(c.subtle_hover))
                    .child(fold_arrow(open, px(12.), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.fold(&folding) {
                            this.unfolded.insert(folding.clone());
                        }
                        cx.notify();
                    }))
            });
        let id = format!("tree-{}", place.key());
        let item = match place {
            Where::Folder(folder) => {
                let shared_by = self.folders.read(cx).shared_by(folder);
                let sign = shared_by.map(|home| div().flex_none().ml_auto().child(home_sign(&home, px(16.))));
                self.tree_keys.item_with(id, FileIcon::folder(), name, None, is_here, cx).children(sign)
            }
            Where::Top(space) if let Some(group) = named_group(space, cx) => {
                self.tree_keys.item_with(id, group_face(group, px(18.), cx), name, None, is_here, cx)
            }
            Where::Top(space) => {
                let faces = faces(space, 16., c.window, cx);
                self.tree_keys.item(id, icon(&place), name, is_here, cx).children(faces)
            }
            _ => self.tree_keys.item(id, icon(&place), name, is_here, cx),
        };
        let item = item.pl(px(DEEPER * depth as f32 + 22.)).child(arrow);
        self.place(item, Row::To(place), cx).into_any_element()
    }

    /// What every place at the side does: a click goes there, and things can be dropped on it.
    fn place(&self, item: Stateful<gpui_kit::Div>, row: Row, cx: &mut Context<Self>) -> Stateful<gpui_kit::Div> {
        let place = row.place();
        let c = cx.style().colors.clone();
        let target = self.folders.read(cx).target(&place);
        let (for_menu, for_tab) = (place.clone(), place.clone());
        let item = item
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu_of_place(for_menu.clone(), event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.open_apart(for_tab.clone(), true, window, cx)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.modifiers().secondary(cx) {
                    this.open_apart(row.place(), true, window, cx);
                } else {
                    this.go_to_row(&row, window, cx);
                }
            }));
        let Some(target) = target else { return item };
        item.drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(c.selected).text_color(c.accent_text))
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(c.selected).text_color(c.accent_text))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedFiles, window, cx| this.drop_on(dragged, target, window, cx)),
            )
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                this.bring(paths.paths().to_vec(), target, cx);
            }))
    }

    fn menu_of_place(&mut self, place: Where, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        #[derive(Clone)]
        enum Act {
            Open,
            Tab,
            Window,
            NewFolder,
            Paste(Destination),
            Pin(Uuid, bool),
            Share(ToShare),
            Rename,
            Trash,
            OpenGroup(Uuid),
            EditGroup(Circle),
            NewGroup,
        }
        let mut all = vec![
            (Picked::from("Open").icon(Icon::Eye), Act::Open),
            (Picked::from("Open in new tab").icon(Icon::Named("tab-add")), Act::Tab),
            (Picked::from("Open in new window").icon(Icon::Apart), Act::Window),
        ];
        if let Some(target) = self.folders.read(cx).target(&place) {
            all.push((Picked::from("New folder").icon(Icon::Named("folder-add")).divided(), Act::NewFolder));
            if self.can_paste(cx) {
                all.push((Picked::from("Paste").icon(Icon::Named("paste")), Act::Paste(target)));
            }
        }
        if let Where::Top(Audience::Circle(id)) = place
            && let Some(group) = Circles::get(id, cx).filter(|circle| circle.name.is_some())
        {
            all.push((Picked::from("Open group").icon(Icon::Named("group")).divided(), Act::OpenGroup(id)));
            all.push((Picked::from("Edit group").icon(Icon::Edit), Act::EditGroup(group.clone())));
        }
        if let Where::Top(Audience::Home | Audience::Private) = place {
            all.push((Picked::from("New group").icon(Icon::Named("group")).divided(), Act::NewGroup));
        }
        if let Where::Folder(id) = place {
            let pinned = self.habits.read(cx).pinned().contains(&id);
            let words = if pinned { "Unpin from sidebar" } else { "Pin to sidebar" };
            all.push((Picked::from(words).icon(Icon::Named("pin")).divided(), Act::Pin(id, !pinned)));
            if let Some(folder) = self.folders.read(cx).get(id).filter(|folder| folder.home.is_none()) {
                let thing = ToShare::new(FILES, id, folder.name.clone());
                all.push((Picked::from("Share").icon(Icon::Named("share")), Act::Share(thing)));
            }
        }
        if self.own_folder(&place, cx).is_some() {
            all.push((Picked::from("Rename").icon(Icon::Named("rename")).keys(shortcut("F2")).divided(), Act::Rename));
            all.push((Picked::from("Move to trash").icon(Icon::Delete).keys(shortcut("Delete")), Act::Trash));
        }
        let (options, acts): (Vec<Picked>, Vec<Act>) = all.into_iter().unzip();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match acts[index].clone() {
                Act::Open => page.go(place.clone(), window, cx),
                Act::Tab => page.open_apart(place.clone(), true, window, cx),
                Act::Window => page.open_apart(place.clone(), false, window, cx),
                Act::NewFolder => {
                    page.go(place.clone(), window, cx);
                    page.make_folder(cx);
                }
                Act::Paste(target) => page.paste(target, cx),
                Act::Share(thing) => share(thing, window, cx),
                Act::Rename => page.rename_place(&place, window, cx),
                Act::Trash => page.trash_place(&place, window, cx),
                Act::OpenGroup(id) => open_group(id, window, cx),
                Act::EditGroup(group) => edit_group(group, window, cx),
                Act::NewGroup => add_group(window, cx),
                Act::Pin(id, pin) => page.habits.update(cx, |habits, cx| habits.pin(id, pin, cx)),
            });
        };
        open_menu(event.position, options, pick, window, cx);
    }
}
