//! Picks photos from the hub that go into something else, such as a post or a message.

use std::{rc::Rc, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, ElementId, Entity, Focusable, Pixels, Role, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, div, px, uniform_list, white,
};
use hub_app::{Account, DraggedFiles, Loaded, online, words};
use hub_client::protocol::WallPhoto;
use hub_ui::{
    ActiveStyle, Asked, Button, Field, Icon, Menu, Picked, Reachable, StyledText, close_dialog, dialog_buttons,
    empty_page, high, menu, open_dialog, with_bar,
};

use crate::{cover::photo, files::as_photo, pictures::Pictures};

const WIDTH: Pixels = px(762.);
const HIGH: Pixels = px(430.);
const TILE: Pixels = px(116.);
const GAP: Pixels = px(4.);
const IN_A_ROW: usize = 6;
/// Older ones are found by searching for them.
const NEWEST: u32 = 3000;

type Done = Rc<dyn Fn(Vec<WallPhoto>, &mut App)>;

struct Choose {
    newest: Loaded<Vec<WallPhoto>>,
    /// What the words in the field lead to, if there are any.
    found: Option<Loaded<Vec<WallPhoto>>>,
    search: Entity<InputState>,
    searching: Option<Task<()>>,
    /// In the order in which they were picked.
    chosen: Vec<WallPhoto>,
    pictures: Entity<Pictures>,
    scroll: UniformListScrollHandle,
    done: Done,
    /// Whether the first click is all there is to choose.
    only_one: bool,
    _typing: Subscription,
}

/// Asks which photos. `chosen` are those that are in it already, and `done` gets all of them, in the order in which they
/// were picked.
pub fn choose_photos(
    title: impl Into<SharedString>,
    chosen: Vec<WallPhoto>,
    done: impl Fn(Vec<WallPhoto>, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    ask(title, chosen, Rc::new(done), false, window, cx);
}

/// Where photos and files that go with something come from.
#[derive(Clone, Copy, PartialEq)]
pub enum AttachFrom {
    Photos,
    ThisComputer,
}

impl AttachFrom {
    pub const ALL: [Self; 2] = [Self::Photos, Self::ThisComputer];

    pub fn choice(self) -> Picked {
        match self {
            Self::Photos => Picked::from("From Photos").icon(Icon::Photos),
            Self::ThisComputer => Picked::from("From this computer").icon(Icon::Folder),
        }
    }
}

/// A button for photos and files that go with something, wherever they are.
pub fn attach_menu(
    id: impl Into<ElementId>,
    button: Button,
    anchor: Anchor,
    choose: impl Fn(AttachFrom, &mut Window, &mut App) + 'static,
) -> Menu {
    let choose = move |attach: Attach, window: &mut Window, cx: &mut App| match attach {
        Attach::From(from) => choose(from, window, cx),
        Attach::Other(_) => {}
    };
    attach_menu_with(id, button, anchor, Vec::new(), choose)
}

/// What somebody chose in an [`attach_menu_with`].
#[derive(Clone, Copy, PartialEq)]
pub enum Attach {
    From(AttachFrom),
    /// One of the `others`, by its place.
    Other(usize),
}

/// The same with `others` below, for what else can go with it.
pub fn attach_menu_with(
    id: impl Into<ElementId>,
    button: Button,
    anchor: Anchor,
    others: Vec<Picked>,
    choose: impl Fn(Attach, &mut Window, &mut App) + 'static,
) -> Menu {
    let choose = Rc::new(choose);
    let options = AttachFrom::ALL.map(AttachFrom::choice).into_iter().chain(others).collect();
    menu(id, button, anchor, options, move |index, window, cx| {
        let choose = choose.clone();
        let chosen = match AttachFrom::ALL.get(index) {
            Some(from) => Attach::From(*from),
            None => Attach::Other(index - AttachFrom::ALL.len()),
        };
        // The menu gives the focus back to its button when it closes, and whoever writes wants to go on.
        window.defer(cx, move |window, cx| choose(chosen, window, cx));
    })
}

/// Asks for photos that the hub has, for something that takes them like those that somebody drags there.
pub fn choose_to_attach(
    take: impl Fn(&DraggedFiles, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let here = window.window_handle();
    let done = move |photos: Vec<WallPhoto>, cx: &mut App| {
        if !photos.is_empty() {
            let ids: Vec<_> = photos.iter().map(|photo| photo.id).collect();
            let files = DraggedFiles::new(ids, Icon::Photos, "Photos");
            _ = here.update(cx, |_, window, cx| take(&files, window, cx));
        }
    };
    choose_photos("Choose photos", Vec::new(), done, window, cx);
}

/// Asks for a single photo, which a click chooses. A video is none.
pub fn choose_one_photo(
    title: impl Into<SharedString>,
    done: impl Fn(WallPhoto, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let done = move |chosen: Vec<WallPhoto>, cx: &mut App| chosen.into_iter().for_each(|photo| done(photo, cx));
    ask(title, Vec::new(), Rc::new(done), true, window, cx);
}

fn ask(
    title: impl Into<SharedString>,
    chosen: Vec<WallPhoto>,
    done: Done,
    only_one: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let make = move |window: &mut Window, cx: &mut App| {
        let choose = cx.new(|cx| Choose::new(chosen, done, only_one, window, cx));
        let focus = choose.read(cx).search.focus_handle(cx);
        Asked::focused(choose, focus)
    };
    open_dialog(title, WIDTH, make, window, cx);
}

impl Choose {
    fn new(chosen: Vec<WallPhoto>, done: Done, only_one: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["files"],
            |this: &mut Self| &mut this.newest,
            move |session| async move { Ok(fitting(session.photos_since(None, Some(NEWEST)).await?.photos, only_one)) },
        );
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search, such as beach or snow"));
        let typing = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        });
        let pictures = Pictures::of(cx);
        let (newest, scroll) = (Loaded::Loading, UniformListScrollHandle::new());
        Self { newest, found: None, search, searching: None, chosen, pictures, scroll, done, only_one, _typing: typing }
    }

    /// Searches once somebody stops typing for a moment.
    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_owned();
        if words.is_empty() {
            (self.found, self.searching) = (None, None);
            return cx.notify();
        }
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let asked = this.update(cx, |_, cx| {
                let session = Account::session(cx);
                online(cx, async move { session.search(None, &words, Some(true)).await })
            });
            let Ok(answer) = asked else { return };
            // Without an answer there is still what was there.
            let Ok(found) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                let found = found.files.iter().filter_map(as_photo).collect();
                this.found = Some(Loaded::Ready(fitting(found, this.only_one)));
                cx.notify();
            });
        }));
    }

    fn photos(&self) -> &Loaded<Vec<WallPhoto>> {
        self.found.as_ref().unwrap_or(&self.newest)
    }

    fn turn(&mut self, it: &WallPhoto, window: &mut Window, cx: &mut Context<Self>) {
        if self.only_one {
            self.chosen = vec![it.clone()];
            return self.done(window, cx);
        }
        match self.chosen.iter().position(|chosen| chosen.id == it.id) {
            Some(at) => drop(self.chosen.remove(at)),
            None => self.chosen.push(it.clone()),
        }
        cx.notify();
    }

    fn tile(&self, it: &WallPhoto, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let place = self.chosen.iter().position(|chosen| chosen.id == it.id);
        let photo_of = it.clone();
        let inset = if place.is_some() { px(8.) } else { px(0.) };
        div()
            .id(it.id)
            .role(if self.only_one { Role::Button } else { Role::CheckBox })
            .aria_label(format!("Photo, {}", words::ago(it.taken_at)))
            .aria_selected(place.is_some())
            .relative()
            .flex_none()
            .size(TILE)
            .rounded(px(8.))
            .when(place.is_some(), |this| this.bg(c.selected_border))
            .hover(|this| this.opacity(0.9))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, window, cx| this.turn(&photo_of, window, cx)))
            .child(div().absolute().inset(inset).child(photo(it, false, px(6.), &self.pictures, window, cx)))
            .when(it.video, |this| {
                let icon = Icon::Play.size(px(16.)).plain().text_color(white());
                this.child(div().absolute().left(px(9.)).bottom(px(9.)).child(icon))
            })
            .children(place.map(|place| {
                div()
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(22.))
                    .h(high(22.))
                    .px(px(5.))
                    .rounded_full()
                    .bg(c.accent_ground)
                    .border_2()
                    .border_color(white())
                    .text_caption(&style)
                    .text_color(c.on_accent)
                    .child((place + 1).to_string())
            }))
            .into_any_element()
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (done, chosen) = (self.done.clone(), std::mem::take(&mut self.chosen));
        close_dialog(window, cx);
        cx.defer(move |cx| done(chosen, cx));
    }
}

fn fitting(mut photos: Vec<WallPhoto>, only_photos: bool) -> Vec<WallPhoto> {
    photos.retain(|it| !(only_photos && it.video));
    photos
}

impl Render for Choose {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.photos().ready().map_or(0, Vec::len);
        let nothing = |icon: Icon, title: &'static str, words: &'static str| {
            let words = empty_page(icon, title, words, cx).p(px(24.));
            div().size_full().flex().items_center().justify_center().child(words).into_any_element()
        };
        let grid = match self.photos() {
            Loaded::Ready(photos) if photos.is_empty() && self.found.is_some() => {
                nothing(Icon::Search, "No results", "Try different words or a person's name.")
            }
            Loaded::Ready(photos) if photos.is_empty() => {
                nothing(Icon::Photos, "No photos yet", "Photos that you add on the Photos page are shown here.")
            }
            Loaded::Ready(_) => {
                let rows = cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                    let photos = this.photos().ready().cloned().unwrap_or_default();
                    let rows = range.map(|row| {
                        let some = photos.iter().skip(row * IN_A_ROW).take(IN_A_ROW);
                        let tiles: Vec<AnyElement> = some.map(|it| this.tile(it, window, cx)).collect();
                        div().flex().gap(GAP).pb(GAP).children(tiles)
                    });
                    rows.collect::<Vec<_>>()
                });
                let list = uniform_list("photos", count.div_ceil(IN_A_ROW), rows).track_scroll(&self.scroll);
                with_bar(list.size_full(), &self.scroll).into_any_element()
            }
            other => other.show(cx, |_| div().into_any_element()),
        };
        let chosen = self.chosen.len();
        let words = match chosen {
            0 => "Done".to_owned(),
            count => format!("Add {}", words::many(count, "photo", "photos")),
        };
        let done =
            Button::new("done", words).primary().on_click(cx.listener(|this, _, window, cx| this.done(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let buttons = match self.only_one {
            true => div().flex().justify_end().child(cancel).into_any_element(),
            false => dialog_buttons(done, cancel, None, cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&self.search, "Search your photos").bare().icon(Icon::Search))
            .child(div().h(HIGH).w_full().child(grid))
            .child(buttons)
    }
}
