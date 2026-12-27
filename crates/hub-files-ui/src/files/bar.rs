//! The top of the page: back, forward, the name of the folder, the tools and the search. And the line at the bottom,
//! with the path.

use gpui_kit::component::input::{Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, ExternalPaths, Role, SharedString, Subscription, Window, div, px,
};
use hub_app::{AccessChip, DraggedFiles, go_to, seen_by_whom, words};
use hub_client::protocol::{File, FileKind, search::Named};
use hub_ui::{
    ActiveStyle, Button, Colors, Field, FileIcon, Icon, OnGlass, Picked, StyledText, Toolbar, Tools, foremost, glass,
    high, is_searching, list_folds, open_menu, status_bar, wide,
};
use hub_views::files::{places::Where, things};

use super::{Explorer, keys::keys, places::icon};

/// The path while somebody types it.
pub struct Typing {
    input: Entity<InputState>,
    /// Places it could become, and the one that the arrow keys are on.
    offers: Vec<Where>,
    picked: Option<usize>,
    _changes: Subscription,
}

/// With less room than this, the search is only a button.
const ROOM_FOR_SEARCH: f32 = 640.;
/// With less, the line at the bottom has only the path and how much there is.
const ROOM_FOR_ALL_BELOW: f32 = 620.;

impl Explorer {
    /// The ways back and forward, the name of what is shown, what can be done here, and the search.
    pub fn toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Toolbar {
        let room = self.whole_room(window, cx);
        let step = |id: &'static str, icon: &'static str, name: &str, able: bool| {
            Button::icon_only(id, Icon::Named(icon), name.to_owned()).disabled(!able)
        };
        let ways = Tools::new()
            .tool(
                step("back", "back", &format!("Back ({})", keys("Alt+Left")), !self.back.is_empty())
                    .leads_back()
                    .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
            )
            .tool(
                step("ahead", "forward", &format!("Forward ({})", keys("Alt+Right")), !self.ahead.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.go_ahead(window, cx))),
            );
        // With little room the search is a button, and takes the place of the rest while somebody uses it.
        let (is_tight, is_searching) = (room < wide(ROOM_FOR_SEARCH).as_f32(), is_searching(&self.search, window, cx));
        let search = Field::new(&self.search, "Search").in_toolbar().icon(Icon::Search);
        let across = || div().flex_grow(1000.).flex_basis(px(0.)).min_w_0().occlude();
        if is_tight && is_searching {
            return Toolbar::new("").inner().places("Folders").lead(across().child(search));
        }
        if let Some(typing) = &self.typing {
            let path = across().child(self.typed(typing, cx));
            let lead = div().flex().flex_grow(1000.).flex_basis(px(0.)).min_w_0().items_center().gap(px(8.));
            return Toolbar::new("").inner().places("Folders").lead(lead.child(ways).child(path));
        }
        // The name opens the list of folders where that has no room of its own.
        let toolbar = Toolbar::new(self.folders.read(cx).name(&self.here)).inner();
        let toolbar = match list_folds(window, cx) {
            true => toolbar,
            false => toolbar.lead(ways).on_title("Enclosing folders", cx.listener(Self::open_way)),
        };
        let toolbar = self.with_tools(toolbar, room, cx);
        if is_tight {
            let find = cx.listener(|this, _: &ClickEvent, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            });
            let find = Button::icon_only("search", Icon::Search, "Search all files").on_click(find);
            return toolbar.right(Tools::new().tool(find));
        }
        toolbar.search(search, wide(240.))
    }

    /// Lists the folders around this one, the nearest first.
    fn open_way(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut way = self.folders.read(cx).way_to(&self.here);
        way.reverse();
        let name = |place: &Where| Picked::from(self.folders.read(cx).name(place)).icon(icon(place));
        let mut options: Vec<Picked> = way.iter().map(name).collect();
        options.push(Picked::from("Go to folder").icon(Icon::Named("forward")).keys(keys("Ctrl+L")).divided());
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match way.get(index) {
                Some(place) => page.go(place.clone(), window, cx),
                None => page.start_typing(window, cx),
            });
        };
        open_menu(event.position(), options, pick, window, cx);
    }

    /// Where somebody is. Every step leads there, and takes what is dropped on it.
    fn path(&self, room: f32, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let folders = self.folders.read(cx);
        let way = folders.way_to(&self.here);
        let way: Vec<(Where, SharedString)> =
            way.into_iter().map(|place| (place.clone(), folders.name(&place).into())).collect();
        let last = way.len() - 1;
        // The first steps go when it becomes too long, but never the last one.
        let letters = |steps: &[(Where, SharedString)]| -> f32 {
            steps.iter().map(|(_, name)| (name.chars().count() as f32 * 6. + 46.).min(200.)).sum()
        };
        let hidden = (0..last).find(|from| letters(&way[*from..]) < room).unwrap_or(last);
        let more = (hidden > 0).then(|| div().flex_none().child("…").child(chevron(&c)));
        let mut steps: Vec<AnyElement> = Vec::new();
        for (depth, (place, name)) in way.into_iter().enumerate().skip(hidden) {
            let target = self.folders.read(cx).target(&place);
            let icon = match &place {
                Where::Folder(_) => FileIcon::folder().size(px(14.)).into_any_element(),
                place => icon(place).size(px(13.)).into_any_element(),
            };
            let step = div()
                .id(("step", depth))
                .flex()
                .flex_shrink(if depth == last { 0. } else { 1. })
                .items_center()
                .gap(px(5.))
                .min_w(px(24.))
                .max_w(px(200.))
                .px(px(5.))
                .h(high(20.))
                .rounded_full()
                .role(Role::Link)
                .when(depth == last, |this| this.text_color(c.text))
                .when(depth < last, |this| {
                    this.hover(|this| this.bg(c.subtle_hover).text_color(c.text))
                        .on_click(cx.listener(move |this, _, window, cx| this.go(place.clone(), window, cx)))
                })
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
                .child(div().flex_none().child(icon))
                .child(div().min_w_0().truncate().child(name));
            if depth > hidden {
                steps.push(chevron(&c).into_any_element());
            }
            steps.push(step.into_any_element());
        }
        let path = div().id("path").flex().flex_1().min_w_0().items_center().gap(px(1.)).ml(px(-5.));
        path.overflow_hidden().children(more).children(steps).into_any_element()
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
                .h(high(30.))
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
                .rounded(px(12.))
                .on_glass(glass(px(12.)).thick(0.6))
                .children(offers);
            foremost(list, 2)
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
            .child(Field::new(&typing.input, "Path").in_toolbar().icon(Icon::Folder))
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

    /// The path, what was just done, who can see what is here, how much there is and how much of it is chosen.
    pub fn status(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let room = self.whole_room(window, cx);
        let has_room = room >= wide(ROOM_FOR_ALL_BELOW).as_f32();
        let files = self.files();
        let size =
            |files: &mut dyn Iterator<Item = &File>| words::size(files.map(|file| file.size).sum::<u64>() as i64);
        let count = match self.chosen.len() {
            0 => things(files.len()),
            // Nobody knows how large folders are.
            some if files.iter().any(|file| file.kind == FileKind::Folder && self.chosen.contains(&file.id)) => {
                format!("{some} of {} selected", files.len())
            }
            some => {
                let bytes = size(&mut files.iter().filter(|file| self.chosen.contains(&file.id)));
                format!("{some} of {} selected, {bytes}", files.len())
            }
        };
        // Whoever puts something here wants to know who finds it. At the top the path says that already.
        let tells = has_room && !matches!(self.here, Where::Top(_));
        let space = self.folders.read(cx).target(&self.here).filter(|_| tells).map(|target| target.space);
        let seen = space.map(|space| {
            let access = match self.here {
                Where::Folder(id) => AccessChip::new("folder-access", Named::file(id), space),
                _ => AccessChip::of("folder-access", space, seen_by_whom(space, cx), []),
            };
            access.plain()
        });
        let said = self.said.clone().map(|words| div().min_w_0().truncate().child(words));
        let more = match self.here {
            Where::Trash => Some(div().child("Items are deleted after 30 days.").into_any_element()),
            Where::Top(_) if has_room => {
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
        // What is beside the path leaves it a good half.
        status_bar(cx)
            .child(self.path(room * 0.5, cx))
            .children(match said {
                Some(said) => Some(said.into_any_element()),
                None => more,
            })
            .children(seen)
            .child(div().flex_none().child(count))
    }
}

/// Between two steps of the path.
fn chevron(c: &Colors) -> impl IntoElement + use<> {
    Icon::ChevronRight.size(px(10.)).flex_none().text_color(c.text_tertiary)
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
