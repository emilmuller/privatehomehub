//! The list at the side: what is at hand, and the tree of all folders. Things can be dropped on all of it.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ExternalPaths, MouseButton, MouseDownEvent, Role, Stateful, Window, div, px,
};
use hub_app::{Circles, DraggedFiles, ToShare, edit_group, faces, go_to, share};
use hub_client::protocol::{Audience, Circle, homes::FILES};
use hub_ui::{
    ActiveStyle, Edge, FileIcon, Icon, Picked, Side, home_sign, open_menu, side, side_heading, side_item,
    side_item_with, side_title,
};

use super::{Explorer, TREE, deeds::Deed, places::Where, spans};
use crate::uploads::Target;

const DEEPER: f32 = 14.;

impl Explorer {
    pub fn tree(&self, window: &Window, cx: &mut Context<Self>) -> Side {
        let folders = self.folders.read(cx);
        let mut rows = Vec::new();
        // From the outside in, and only what is open.
        let mut waiting: Vec<_> = folders.tops().rev().map(|top| (top, 0)).collect();
        while let Some((place, depth)) = waiting.pop() {
            let inside = folders.inside(&place);
            let open = self.unfolded.contains(&place);
            rows.push((place, depth, (!inside.is_empty()).then_some(open)));
            if open {
                waiting.extend(inside.iter().rev().map(|id| (Where::Folder(*id), depth + 1)));
            }
        }
        // A folder that somebody else deleted, or that is not known yet, is left out.
        let pinned = self.habits.read(cx).pinned().iter();
        let pinned: Vec<Where> = pinned.filter(|id| folders.get(**id).is_some()).map(|id| Where::Folder(*id)).collect();

        let rows: Vec<AnyElement> =
            rows.into_iter().map(|(place, depth, open)| self.branch(place, depth, open, cx)).collect();
        let pins: Vec<AnyElement> = pinned
            .into_iter()
            .map(|place| {
                let name = self.folders.read(cx).name(&place);
                let id = format!("pinned-{}", place.key());
                let item = side_item_with(id, FileIcon::folder(), name, None, false, cx);
                self.place(item, place, cx).into_any_element()
            })
            .collect();
        let recent = side_item("recent", Icon::Clock, "Recent", None, self.here == Where::Recent, cx)
            .on_click(cx.listener(|this, _, window, cx| this.go(Where::Recent, window, cx)));
        let photos =
            side_item("photos", Icon::Photos, "Photos", None, false, cx).on_click(|_, _, cx| go_to("photos", cx));
        let c = cx.style().colors.clone();
        let trash = side_item("trash-place", Icon::Delete, "Trash", None, self.here == Where::Trash, cx)
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(c.critical_background).text_color(c.critical))
            .on_drop(cx.listener(|this, dragged: &DraggedFiles, window, cx| {
                this.with_dropped(dragged, window, cx, |this, files, window, cx| {
                    this.act(Deed::Trash, &files, window, cx)
                });
            }))
            .on_click(cx.listener(|this, _, window, cx| this.go(Where::Trash, window, cx)));
        let list = div()
            .id("tree")
            .role(Role::Tree)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.))
            .px(px(8.))
            .pb(px(8.))
            .child(recent)
            .child(photos)
            .when(!pins.is_empty(), |this| this.child(side_heading("Pinned", cx)).children(pins))
            .child(side_heading("Folders", cx))
            .children(rows)
            .child(div().flex_none().h(px(10.)))
            .child(trash);
        // The path is above it then, and the corner of the window says that these are the files.
        let title = (!spans(cx)).then(|| side_title("Files", div(), window, cx));
        let list = list.when(title.is_none(), |this| this.pt(px(8.)));
        let content = div().size_full().flex().flex_col().children(title).child(list);
        side(TREE.0, Edge::Left, TREE.1, content, cx)
    }

    /// One folder of the tree. `open` says whether its insides are shown, if it has any.
    fn branch(&self, place: Where, depth: usize, open: Option<bool>, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.style().colors.clone();
        let is_here = self.here == place;
        let name = self.folders.read(cx).name(&place);
        let folding = place.clone();
        let icon_of_arrow = if open == Some(true) { Icon::ChevronDown } else { Icon::ChevronRight };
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
                    .child(icon_of_arrow.size(px(12.)).text_color(c.text_tertiary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if open {
                            this.unfolded.remove(&folding);
                        } else {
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
                side_item_with(id, FileIcon::folder(), name, None, is_here, cx).children(sign)
            }
            Where::Top(space) => {
                let faces = faces(space, 16., cx.style().colors.side, cx);
                side_item(id, place.icon(), name, None, is_here, cx).children(faces)
            }
            _ => side_item(id, place.icon(), name, None, is_here, cx),
        };
        let item = item.pl(px(DEEPER * depth as f32 + 22.)).child(arrow);
        self.place(item, place, cx).into_any_element()
    }

    /// What every place at the side does: a click goes there, and things can be dropped on it.
    fn place(&self, item: Stateful<gpui_kit::Div>, place: Where, cx: &mut Context<Self>) -> Stateful<gpui_kit::Div> {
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
                    this.open_apart(place.clone(), true, window, cx);
                } else {
                    this.go(place.clone(), window, cx);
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
            Paste(Target),
            Pin(uuid::Uuid, bool),
            Share(ToShare),
            Group(Circle),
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
            all.push((Picked::from("Edit group").icon(Icon::Edit).divided(), Act::Group(group.clone())));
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
                Act::Group(group) => edit_group(group, window, cx),
                Act::Pin(id, pin) => page.habits.update(cx, |habits, cx| habits.pin(id, pin, cx)),
            });
        };
        open_menu(event.position, options, pick, window, cx);
    }
}
