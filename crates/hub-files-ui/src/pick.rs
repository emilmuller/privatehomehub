//! Small menus that several places share.

use std::{path::PathBuf, pin::Pin, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, ElementId, Entity, Pixels, Point, Window, point, px};
use hub_app::{AddWho, WhoPicked, ask_files, ask_folders, ask_for_whom, ask_hub, for_whom};
use hub_client::{
    Session,
    protocol::{Album, Audience, Destination, NewAlbum, Tagged},
};
use hub_ui::{AskName, Button, Icon, Kind, Picked, menu};
use hub_views::people::Known;
use uuid::Uuid;

use crate::uploads::{PHOTOS, Uploads};

/// Asks for files and who may see them.
pub fn upload_button(uploads: Entity<Uploads>, cx: &App) -> impl IntoElement + use<> {
    let trigger = Button::new("upload", "Upload photos").icon(Icon::Upload).primary().folds();
    for_whom("upload-menu", trigger, cx, move |space, window, cx| photos_for(space, uploads.clone(), window, cx))
}

/// The same from the keyboard and from other places in the app.
pub fn ask_for_photos(uploads: Entity<Uploads>, window: &mut Window, cx: &mut App) {
    // Under the button, which is beside those of the window.
    let place = point(window.viewport_size().width - px(300.), px(44.));
    ask_for_whom(place, None, move |space, window, cx| photos_for(space, uploads.clone(), window, cx), window, cx);
}

fn photos_for(space: Audience, uploads: Entity<Uploads>, window: &Window, cx: &mut App) {
    ask_for(uploads, Destination { space, parent: None }, Wanted::Photos, window, cx);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wanted {
    Photos,
    Files,
    Folder,
}

pub fn ask_for(uploads: Entity<Uploads>, target: Destination, wanted: Wanted, window: &Window, cx: &mut App) {
    let asked: Pin<Box<dyn Future<Output = Vec<PathBuf>>>> = match wanted {
        Wanted::Photos => Box::pin(ask_files("Upload photos and videos", Some(PHOTOS), window)),
        Wanted::Files => Box::pin(ask_files("Upload files", None, window)),
        Wanted::Folder => Box::pin(ask_folders("Upload folders", window)),
    };
    cx.spawn(async move |cx| {
        let paths = asked.await;
        if !paths.is_empty() {
            uploads.update(cx, |uploads, cx| uploads.add(paths, target, wanted == Wanted::Photos, cx));
        }
    })
    .detach();
}

/// Lets somebody pick an album, or make a new one. `space` is who can see it then.
pub fn album(
    id: impl Into<ElementId>,
    trigger: Button,
    albums: Vec<Album>,
    space: Audience,
    on_pick: impl Fn(Uuid, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    // Into one of another home goes a copy, whoever can see the photo here.
    let (mut albums, theirs): (Vec<Album>, Vec<Album>) = albums.into_iter().partition(|album| album.home.is_none());
    albums.retain(|album| album.space == space);
    let own = albums.len();
    albums.extend(theirs.into_iter().filter(|album| album.home.as_ref().is_some_and(|home| home.can_edit)));
    let mut options = vec![Picked::from("New album…").icon(Icon::Add)];
    options.extend(albums.iter().enumerate().map(|(index, album)| {
        let option = match &album.home {
            Some(home) => Picked::from(format!("{} ({})", album.name, home.name)).icon(Icon::Named("homes")),
            None => Picked::from(album.name.clone()).icon(Icon::Album),
        };
        if index == 0 || index == own { option.divided() } else { option }
    }));
    let on_pick = Rc::new(on_pick);
    menu(id, trigger, Anchor::BottomCenter, options, move |index, window, cx| {
        match index.checked_sub(1).and_then(|index| albums.get(index)) {
            Some(album) => on_pick(album.id, window, cx),
            None => {
                let on_pick = on_pick.clone();
                new_album(space, move |album, window, cx| on_pick(album, window, cx), window, cx);
            }
        }
    })
}

/// Asks who may see a new album and what it is called.
pub fn ask_for_album(
    at: Point<Pixels>,
    on_made: impl Fn(Uuid, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_made = Rc::new(on_made);
    let pick = move |space: Audience, window: &mut Window, cx: &mut App| {
        let on_made = on_made.clone();
        new_album(space, move |album, window, cx| on_made(album, window, cx), window, cx);
    };
    ask_for_whom(at, None, pick, window, cx);
}

fn new_album(
    space: Audience,
    on_made: impl Fn(Uuid, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let make = move |name: String, cx: &mut App| {
        ask_hub(async move |session: Session| session.create_album(&NewAlbum { space, name }).await, cx)
    };
    let then = move |album: Album, window: &mut Window, cx: &mut App| on_made(album.id, window, cx);
    AskName::new("New album", "Name", "Create").ask(make, then, window, cx);
}

/// A button for whom to tag. `without` says who is tagged already.
pub fn who<V: 'static>(
    button: impl Fn() -> Button + 'static,
    anchor: Anchor,
    without: impl Fn(&App) -> Vec<Uuid> + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
    on_pick: impl Fn(&mut V, Tagged, &mut Context<V>) + 'static,
) -> Entity<AddWho> {
    let add = cx.new(|cx| AddWho::new(button, anchor, without, window, cx));
    cx.subscribe(&add, move |this, _, WhoPicked(known), cx| on_pick(this, tagged(known), cx)).detach();
    add
}

pub fn tagged(known: &Known) -> Tagged {
    match known.contact {
        Some(_) => Tagged::Contact(known.id),
        None => Tagged::Person(known.id),
    }
}

pub fn quiet(id: &'static str, label: &'static str, icon: Icon) -> Button {
    Button::new(id, label).icon(icon).kind(Kind::Subtle)
}
