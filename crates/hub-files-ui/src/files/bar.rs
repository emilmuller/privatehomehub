//! The top of the page: back, forward, up, and the path, which can be clicked and typed. And the line at the bottom.

use gpui_kit::component::input::{Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Entity, ExternalPaths, Role, SharedString, Subscription, Window,
    deferred, div, px,
};
use hub_app::{DraggedFiles, go_to, words};
use hub_client::protocol::{File, FileKind};
use hub_ui::{
    ActiveStyle, Button, Field, FileIcon, Icon, Picked, StyledText, Toolbar, is_searching, list_folds, menu, open_menu,
    status_bar,
};

use super::{Explorer, habits::View, keys::keys, order::Column, places::Where, things};
use crate::pick::{self, Wanted};

/// The path while somebody types it.
pub struct Typing {
    input: Entity<InputState>,
    /// Places it could become, and the one that the arrow keys are on.
    offers: Vec<Where>,
    picked: Option<usize>,
    _changes: Subscription,
}

/// With less over the files, the search is only a button.
const ROOM_FOR_SEARCH: f32 = 640.;

/// What the search takes of the room over the files while nobody uses it.
fn search_width(room: f32) -> f32 {
    if room < ROOM_FOR_SEARCH { 40. } else { (room * 0.2).clamp(172., 220.) }
}

impl Explorer {
    pub fn toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Toolbar {
        let room = self.whole_room(window, cx);
        let up = self.folders.read(cx).up(&self.here).is_some();
        let step = |id: &'static str, icon: &'static str, name: &str, able: bool| {
            Button::icon_only(id, Icon::Named(icon), name.to_owned()).disabled(!able)
        };
        let ways = div().flex().flex_none().occlude().ml(px(-8.)).child(
            step("back", "back", &format!("Back ({})", keys("Alt+Left")), !self.back.is_empty())
                .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
        );
        // The path leads up as well, and the mouse and the keys go forward.
        let ways = match list_folds(window, cx) {
            true => ways,
            false => ways
                .child(
                    step("ahead", "forward", &format!("Forward ({})", keys("Alt+Right")), !self.ahead.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.go_ahead(window, cx))),
                )
                .child(
                    step("up", "up-level", &format!("Up ({})", keys("Alt+Up")), up)
                        .on_click(cx.listener(|this, _, window, cx| this.go_up(window, cx))),
                ),
        };
        let path = div().flex_1().min_w_0().occlude().child(self.path(room, cx));
        // It takes whatever the tools leave.
        let lead = div()
            .flex()
            .flex_grow(1000.)
            .flex_basis(px(0.))
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .child(ways)
            .child(path);

        let look = self.look(cx);
        let views = [
            ("Extra large icons", "Ctrl+Shift+1", Icon::Named("large-icons")),
            ("Large icons", "Ctrl+Shift+2", Icon::Named("large-icons")),
            ("Small icons", "Ctrl+Shift+3", Icon::Named("small-icons")),
            ("Details", "Ctrl+Shift+4", Icon::Named("details")),
        ];
        let sorts = [("Name", Column::Name), ("Added", Column::Added), ("Type", Column::Kind), ("Size", Column::Size)];
        let now = View::ALL.iter().position(|view| *view == look.view).unwrap_or(1);
        let mut options: Vec<Picked> = Vec::new();
        for (index, (name, shortcut, icon)) in views.into_iter().enumerate() {
            let picked = Picked::from(name).keys(keys(shortcut));
            options.push(picked.icon(if index == now { Icon::Check } else { icon }));
        }
        for (index, (name, column)) in sorts.into_iter().enumerate() {
            let icon = match look.by {
                Some(by) if by == column && look.down => Icon::Named("sort-down"),
                Some(by) if by == column => Icon::Named("sort-up"),
                _ => Icon::Named("sort"),
            };
            let picked = Picked::from(format!("Sort by {}", name.to_lowercase())).icon(icon);
            options.push(if index == 0 { picked.divided() } else { picked });
        }
        let page = cx.weak_entity();
        let trigger = Button::icon_only("view", views[now].2, "View and sort");
        let view = menu("view-menu", trigger, Anchor::TopRight, options, move |index, _, cx| {
            let _ = page.update(cx, |page, cx| match index.checked_sub(View::ALL.len()) {
                None => page.look_as(View::ALL[index], cx),
                Some(sort) => page.sort_by(sorts[sort].1, cx),
            });
        });
        let aside =
            Button::icon_only("aside-button", Icon::Named("preview-pane"), format!("Details pane ({})", keys("Alt+P")))
                .on_click(cx.listener(|this, _, _, cx| this.turn_aside(cx)));
        let aside = gpui_kit::component::Selectable::selected(aside, self.habits.read(cx).aside());
        // With little room the search is a button, and takes the place of the path while somebody uses it.
        let (is_tight, is_searching) = (room < ROOM_FOR_SEARCH, is_searching(&self.search, window, cx));
        let toolbar = Toolbar::new("").inner();
        let toolbar = if is_tight && is_searching { toolbar } else { toolbar.lead(lead) };
        let search = Field::new(&self.search, "Search").bare().icon(Icon::Search);
        let toolbar = toolbar.right(match (is_tight, is_searching) {
            (true, false) => div().child(Button::icon_only("search", Icon::Search, "Search all files").on_click(
                cx.listener(|this, _, window, cx| this.search.update(cx, |search, cx| search.focus(window, cx))),
            )),
            (true, true) => div().w(px((room - 290.).max(120.))).px(px(4.)).child(search),
            (false, _) => div().w(px(search_width(room))).px(px(4.)).child(search),
        });
        let toolbar = toolbar.right(view);
        // It has no room there in a narrow window.
        let toolbar = if self.can_have_aside(window, cx) { toolbar.right(aside) } else { toolbar };
        let Some(target) = self.folders.read(cx).target(&self.here) else { return toolbar };
        let uploads = self.uploads.clone();
        let page = cx.entity().downgrade();
        let options = vec![
            Picked::from("New folder").icon(Icon::Named("folder-add")).keys(keys("Ctrl+Shift+N")),
            Picked::from("Upload files").icon(Icon::File).divided(),
            Picked::from("Upload folder").icon(Icon::Upload),
        ];
        let trigger = match list_folds(window, cx) {
            true => Button::icon_only("add", Icon::Add, "Add"),
            false => Button::new("add", "Add").icon(Icon::Add).primary(),
        };
        let add = menu("add-menu", trigger, Anchor::TopRight, options, move |index, window, cx| match index {
            0 => {
                let _ = page.update(cx, |page, cx| page.make_folder(cx));
            }
            1 => pick::ask_for(uploads.clone(), target, Wanted::Files, window, cx),
            _ => pick::ask_for(uploads.clone(), target, Wanted::Folder, window, cx),
        });
        toolbar.right(div().px(px(4.)).child(add))
    }

    /// Where somebody is. Every step leads there, the arrows between them list what else is there, and a click next to
    /// them lets one type.
    fn path(&self, room: f32, cx: &mut Context<Self>) -> AnyElement {
        if let Some(typing) = &self.typing {
            return self.typed(typing, cx);
        }
        let style = cx.style();
        let c = style.colors.clone();
        let folders = self.folders.read(cx);
        let way: Vec<(Where, SharedString)> = folders
            .way_to(&self.here)
            .into_iter()
            .map(|place| (folders.name(&place), place))
            .map(|(n, p)| (p, n))
            .collect();
        let last = way.len() - 1;
        // The first steps go when it becomes too long, but never the last one.
        let letters = |steps: &[(Where, SharedString)]| -> f32 {
            steps.iter().map(|(_, name)| (name.chars().count() as f32 * 7. + 40.).min(200.)).sum()
        };
        // What the buttons and the search around it leave.
        let room = room - search_width(room) - 370.;
        let hidden = (0..last).find(|from| letters(&way[*from..]) < room).unwrap_or(last);
        let icon = way[0].0.icon();
        let more = (hidden > 0).then(|| {
            let hidden = way[..hidden].to_vec();
            let options = hidden.iter().rev().map(|(_, name)| Picked::from(name.clone()).icon(Icon::Folder)).collect();
            let page = cx.weak_entity();
            let trigger = Button::icon_only("more-steps", Icon::More, "More folders");
            menu("more-steps-menu", trigger, Anchor::TopLeft, options, move |index, window, cx| {
                let place = hidden[hidden.len() - 1 - index].0.clone();
                let _ = page.update(cx, |page, cx| page.go(place, window, cx));
            })
        });
        let mut steps: Vec<AnyElement> = Vec::new();
        for (depth, (place, name)) in way.iter().enumerate().skip(hidden) {
            let target = self.folders.read(cx).target(place);
            let (to, for_arrow) = (place.clone(), place.clone());
            let step = div()
                .id(("step", depth))
                .flex_shrink(if depth == last { 0. } else { 1. })
                .min_w(px(24.))
                .max_w(px(200.))
                .px(px(6.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .text_body(&style)
                .role(Role::Link)
                .hover(|this| this.bg(c.subtle_hover))
                .when(depth < last, |this| this.text_color(c.text_secondary))
                .when_some(target, |this, target| {
                    let (glow, text) = (c.selected, c.accent_text);
                    this.drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow).text_color(text))
                        .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).text_color(text))
                        .on_drop(cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                            this.drop_on(dragged, target, window, cx);
                        }))
                        .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                            this.bring(paths.paths().to_vec(), target, cx);
                        }))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    // The last one is where somebody is already, so they want to type.
                    if to == this.here { this.start_typing(window, cx) } else { this.go(to.clone(), window, cx) }
                }))
                .child(div().truncate().child(name.clone()));
            steps.push(step.into_any_element());
            if self.folders.read(cx).inside(place).is_empty() {
                continue;
            }
            let arrow = div()
                .id(("inside", depth))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(px(4.))
                .hover(|this| this.bg(c.subtle_hover))
                .child(Icon::ChevronRight.size(px(12.)).text_color(c.text_tertiary))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_inside(&for_arrow, event, window, cx);
                }));
            steps.push(arrow.into_any_element());
        }
        div()
            .id("path")
            .flex()
            .items_center()
            .w_full()
            .h(style.metrics.control_height)
            .pl(px(9.))
            .pr(px(4.))
            .rounded(style.metrics.control_radius)
            .border_1()
            .border_color(c.field_edge)
            .bg(c.field)
            .overflow_hidden()
            .on_click(cx.listener(|this, _, window, cx| this.start_typing(window, cx)))
            .child(icon.size(px(16.)).flex_none().mr(px(3.)).text_color(c.text_secondary))
            .children(more)
            .children(steps)
            .into_any_element()
    }

    /// Lists the folders in a step of the path.
    fn open_inside(&mut self, place: &Where, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        const MOST: usize = 24;
        let folders = self.folders.read(cx);
        let ids: Vec<Where> = folders.inside(place).iter().take(MOST).map(|id| Where::Folder(*id)).collect();
        let way = folders.way_to(&self.here);
        let option = |place: &Where| {
            let icon = if way.contains(place) { Icon::Check } else { Icon::Folder };
            Picked::from(folders.name(place)).icon(icon)
        };
        let options = ids.iter().map(option).collect();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.go(ids[index].clone(), window, cx));
        };
        open_menu(event.position(), options, pick, window, cx);
    }

    pub fn start_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.is_some() {
            return;
        }
        let path = match &self.here {
            Where::Found(_) => String::new(),
            here => self.folders.read(cx).written(here),
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Enter a path, such as Trips/Italy"));
        input.update(cx, |input, cx| {
            let all = path.len();
            input.set_value(path, window, cx);
            input.set_selected_range(0..all, cx);
            input.focus(window, cx);
        });
        let changes = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let text = input.read(cx).value();
                let offers = this.folders.read(cx).suggest(&text, &this.here);
                if let Some(typing) = &mut this.typing {
                    (typing.offers, typing.picked) = (offers, None);
                }
                cx.notify();
            }
            InputEvent::Blur => this.stop_typing(window, cx),
            _ => {}
        });
        self.typing = Some(Typing { input, offers: Vec::new(), picked: None, _changes: changes });
        cx.notify();
    }

    pub fn stop_typing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.typing.take().is_some() {
            cx.notify();
        }
    }

    /// Goes where somebody typed, or to what they picked from the list.
    fn go_where_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else { return };
        let text = typing.input.read(cx).value();
        let picked = typing.picked.and_then(|picked| typing.offers.get(picked).cloned());
        let place = picked.or_else(|| self.folders.read(cx).find(&text, &self.here));
        match place {
            Some(place) => self.go(place, window, cx),
            None => {
                self.trouble = Some(format!("Folder “{}” not found.", text.trim()).into());
                cx.notify();
            }
        }
    }

    fn typed(&self, typing: &Typing, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let folders = self.folders.read(cx);
        let offers = typing.offers.iter().enumerate().map(|(index, place)| {
            let (name, path) = (folders.name(place), folders.written(place));
            let around = path.rsplit_once('/').map(|(around, _)| around.replace('/', " › "));
            let place = place.clone();
            div()
                .id(("offer", index))
                .role(Role::ListBoxOption)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(30.))
                .px(px(8.))
                .rounded(px(5.))
                .text_body(&style)
                .map(|this| match typing.picked == Some(index) {
                    true => this.bg(c.accent.opacity(0.15)),
                    false => this.hover(|this| this.bg(c.subtle_hover)),
                })
                // Before the field loses the focus, which would close the list.
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.go(place.clone(), window, cx);
                    }),
                )
                .child(FileIcon::folder().size(px(16.)))
                .child(div().flex_none().child(name))
                .children(around.map(|around| div().min_w_0().truncate().text_caption(&style).child(around)))
        });
        let offers: Vec<_> = offers.collect();
        let list = (!offers.is_empty()).then(|| {
            let list = div()
                .id("offers")
                .occlude()
                .absolute()
                .top(style.metrics.control_height + px(4.))
                .left_0()
                .w_full()
                .min_w(px(320.))
                .p(px(5.))
                .rounded(px(9.))
                .bg(c.flyout)
                .border_1()
                .border_color(c.card_border)
                .shadow_lg()
                .children(offers);
            deferred(list).with_priority(2)
        });
        let walk = |by: isize| {
            move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(typing) = this.typing.as_mut().filter(|typing| !typing.offers.is_empty()) {
                    let count = typing.offers.len() as isize;
                    let now = typing.picked.map_or(if by > 0 { -1 } else { count }, |now| now as isize);
                    typing.picked = Some((now + by).rem_euclid(count) as usize);
                    cx.notify();
                }
            }
        };
        let (down, up) = (walk(1), walk(-1));
        div()
            .id("typing")
            .relative()
            .w_full()
            // Otherwise the field takes these keys for itself.
            .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| {
                cx.stop_propagation();
                down(this, window, cx);
            }))
            .capture_action(cx.listener(move |this, _: &MoveUp, window, cx| {
                cx.stop_propagation();
                up(this, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                this.go_where_typed(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.stop_typing(window, cx);
                window.focus(&this.focus, cx);
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                this.complete(window, cx);
            }))
            .child(Field::new(&typing.input, "Path").bare().icon(Icon::Folder))
            .children(list)
            .into_any_element()
    }

    /// Writes out the first place that fits, to go on from there.
    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else { return };
        let Some(place) = typing.offers.get(typing.picked.unwrap_or(0)) else { return };
        let path = self.folders.read(cx).written(place) + "/";
        let input = typing.input.clone();
        input.update(cx, |input, cx| {
            let end = path.len();
            input.set_value(path, window, cx);
            input.set_selected_range(end..end, cx);
            cx.emit(InputEvent::Change);
        });
    }

    /// How much there is, how much of it is chosen, and what was just done.
    pub fn status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let files = self.files();
        let size =
            |files: &mut dyn Iterator<Item = &File>| words::size(files.map(|file| file.size).sum::<u64>() as i64);
        let chosen = (!self.chosen.is_empty()).then(|| {
            let bytes = size(&mut files.iter().filter(|file| self.chosen.contains(&file.id)));
            // Nobody knows how large folders are.
            match files.iter().any(|file| file.kind == FileKind::Folder && self.chosen.contains(&file.id)) {
                true => format!("{} selected", self.chosen.len()),
                false => format!("{} selected, {bytes}", self.chosen.len()),
            }
        });
        let said = self.said.clone().map(|words| div().min_w_0().truncate().child(words));
        let more = match self.here {
            Where::Trash => Some(div().child("Items are deleted after 30 days.").into_any_element()),
            Where::Top(_) => {
                let link = word("to-photos", "Photos", |_, _, cx| go_to("photos", cx), cx);
                Some(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child("Photos that aren't in a folder are in")
                        .child(link)
                        .into_any_element(),
                )
            }
            _ => None,
        };
        status_bar(cx)
            .child(div().flex_none().child(things(files.len())))
            .children(chosen.map(|chosen| div().flex_none().child(chosen)))
            .child(div().flex_1())
            .children(match said {
                Some(said) => Some(said.into_any_element()),
                None => more,
            })
    }
}

/// A word in the line at the bottom that does something.
fn word(
    id: &'static str,
    word: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let c = &cx.style().colors;
    let (color, line) = (c.accent_text, c.subtle_hover);
    let word = div().id(id).role(Role::Link).flex_none().px(px(4.)).mx(px(-4.)).rounded(px(4.)).child(word);
    word.cursor_pointer().text_color(color).hover(move |this| this.bg(line)).on_click(on_click).into_any_element()
}
