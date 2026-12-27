//! A PDF in a window of its own, at the page that somebody wants to see, such as the one that a line in the wiki rests on.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, FocusHandle, Global, KeyDownEvent, SharedString, Window, div};
use hub_app::{Account, AskHub, InTab, Loaded, Print, Spot, Thing, did_not_work, show};
use hub_client::protocol::File;
use hub_ui::{Button, Icon, Toolbar, screen};
use uuid::Uuid;

use crate::{
    files::{Pages, show_in_folder},
    pictures::{Pictures, open_elsewhere},
};

/// What the keys of these windows begin with. The rest is the id of the file.
pub const DOCUMENT: &str = "document";

const SIZE: (f32, f32) = (820., 980.);

/// Where somebody wants to go in a document. Its window can be open already.
#[derive(Default)]
struct Wanted(HashMap<Uuid, Spot>);

impl Global for Wanted {}

/// The document, by the id of the file.
pub fn thing(file: Uuid) -> Thing {
    let name: SharedString = "Document".into();
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Document::new(file, window, cx));
    Thing::new(format!("{DOCUMENT}:{file}"), name, Icon::File, SIZE, make)
}

/// Whether [`open`] can show it.
pub fn has_pages(file: &File) -> bool {
    file.mime == "application/pdf"
}

/// Opens a PDF, at a place in it if there is one.
pub fn open(file: &File, spot: Option<Spot>, cx: &mut App) {
    if let Some(spot) = spot {
        cx.default_global::<Wanted>().0.insert(file.id, spot);
    }
    show(thing(file.id), cx);
}

struct Document {
    id: Uuid,
    focus: FocusHandle,
    file: Loaded<File>,
    pages: Option<Entity<Pages>>,
    /// The name that its window has.
    known_as: SharedString,
}

impl Document {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let call = move |session: hub_client::Session| async move { session.file(id).await };
        Loaded::follow(cx, &["files"], |this: &mut Self| &mut this.file, call);
        cx.default_global::<Wanted>();
        cx.observe_global::<Wanted>(|_, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { id, focus, file: Loaded::Loading, pages: None, known_as: SharedString::default() }
    }

    fn pages(&mut self, cx: &mut Context<Self>) -> Option<Entity<Pages>> {
        let file = self.file.ready()?.clone();
        let pages = self.pages.get_or_insert_with(|| {
            let pictures = Pictures::of(cx);
            let pages = cx.new(|cx| Pages::new(&file, &pictures, cx));
            // The page that is in view stands above it.
            cx.observe(&pages, |_, _, cx| cx.notify()).detach();
            pages
        });
        let pages = pages.clone();
        let is_wanted = cx.global::<Wanted>().0.contains_key(&self.id);
        if let Some(spot) = is_wanted.then(|| cx.global_mut::<Wanted>().0.remove(&self.id)).flatten() {
            self.go_to(&pages, spot, cx);
        }
        Some(pages)
    }

    fn go_to(&self, pages: &Entity<Pages>, spot: Spot, cx: &mut Context<Self>) {
        let words = match spot {
            Spot::Page(page) => return pages.update(cx, |pages, cx| pages.go_to(page, cx)),
            Spot::Words(words) => words,
        };
        let (session, id, pages) = (Account::session(cx), self.id, pages.clone());
        cx.ask(async move { session.page_that_says(id, &words).await }, move |_, page, cx| {
            // Without an answer, it stays at its beginning.
            if let Ok(Some(page)) = page {
                pages.update(cx, |pages, cx| pages.go_to(page, cx));
            }
        })
        .detach();
    }
}

impl Render for Document {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = self.pages(cx);
        let Some((file, pages)) = self.file.ready().cloned().zip(pages) else {
            let body = self.file.show(cx, |_| div().into_any_element());
            return screen(Toolbar::new(""), body, cx);
        };
        let name = SharedString::from(file.title().to_owned());
        if self.known_as != name {
            self.known_as = name.clone();
            InTab::here(window, cx).shows(format!("{DOCUMENT}:{}", self.id), name.clone(), Icon::File, window, cx);
        }
        let (page, count) = pages.read(cx).at();
        let toolbar = Toolbar::new(name);
        let toolbar = if count > 1 { toolbar.detail(format!("Page {page} of {count}")) } else { toolbar };
        let folder = {
            let file = file.clone();
            Button::icon_only("show-in-folder", Icon::Folder, "Show in folder")
                .on_click(move |_, _, cx| show_in_folder(&file, cx))
        };
        let elsewhere = Button::new("open-elsewhere", "Open in another app").icon(Icon::Apart).folds().on_click({
            let file = file.clone();
            move |_, _, cx| open_in_program(&file, cx)
        });
        let keys = pages.clone();
        let on_key = move |event: &KeyDownEvent, _: &mut Window, cx: &mut App| {
            let modifiers = event.keystroke.modifiers;
            if !modifiers.modified() && keys.update(cx, |pages, cx| pages.on_key(&event.keystroke.key, cx)) {
                cx.stop_propagation();
            }
        };
        screen(toolbar.right(elsewhere).right(folder), pages, cx)
            .track_focus(&self.focus)
            .on_key_down(on_key)
            // That program prints it, too.
            .on_action(move |_: &Print, _, cx| open_in_program(&file, cx))
    }
}

/// In whatever program somebody has for documents.
fn open_in_program(file: &File, cx: &mut App) {
    let opened = open_elsewhere(file, cx);
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            cx.update(|cx| did_not_work("Couldn't open the document.", &error, cx));
        }
    })
    .detach();
}
