//! Small menus that several places share.

use std::{path::PathBuf, pin::Pin, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, ElementId, Entity, Pixels, Point, Window, point, px};
use hub_app::{AddWho, WhoPicked, ask_files, ask_folders, ask_for_whom, ask_hub, for_whom};
use hub_client::{
    Session,
    protocol::{Album, Audience, Destination, NewAlbum, Tagged},
};
use hub_ui::{AskName, Button, Icon, Kind, Menu, Picked, Tools, menu};
use hub_views::people::Known;
use uuid::Uuid;

use crate::{
    organizer::Organizer,
    uploads::{Goes, PHOTOS, Uploads},
};

/// Uploads photos, and the assistant puts them where they belong. The arrow beside it is for whoever wants to choose who may
/// see them, which everyone has to where there is no AI.
pub fn upload_photos(uploads: Entity<Uploads>, cx: &mut App) -> AnyElement {
    let is_ready = Organizer::is_ready(cx);
    let button = || Button::new("upload", "Upload photos").icon(Icon::Upload).folds();
    let trigger = if is_ready { arrow() } else { button().primary() };
    let choose = {
        let uploads = uploads.clone();
        for_whom("upload-menu", trigger, cx, move |space, window, cx| photos_for(space, uploads.clone(), window, cx))
    };
    if !is_ready {
        return choose.into_any_element();
    }
    let upload = button().on_click(move |_, window, cx| {
        ask_for(uploads.clone(), Goes::Organized, Wanted::Photos, window, cx);
    });
    Tools::new().tool(upload).tool(choose).into_any_element()
}

fn arrow() -> Button {
    Button::arrow_only("upload-choices", false, "More upload options")
}

/// The same for files of any kind. `here` is the folder that somebody looks at, if things can be put into that.
pub fn upload_files(uploads: Entity<Uploads>, here: Option<Destination>, has_room: bool, cx: &mut App) -> Tools {
    let is_ready = Organizer::is_ready(cx);
    let private = Destination { space: Audience::Private, parent: None };
    let usual = if is_ready { Goes::Organized } else { here.unwrap_or(private).into() };
    let button = match has_room {
        true => Button::new("upload", "Upload").icon(Icon::Upload),
        false => Button::icon_only("upload", Icon::Upload, "Upload files"),
    };
    let upload = {
        let uploads = uploads.clone();
        button.on_click(move |_, window, cx| ask_for(uploads.clone(), usual, Wanted::Files, window, cx))
    };
    Tools::new().tool(upload).tool(where_to(uploads, here.unwrap_or(private), here.is_some(), is_ready))
}

/// Whether the assistant finds a place for them or they go into this folder.
fn where_to(uploads: Entity<Uploads>, folder: Destination, is_here: bool, is_ready: bool) -> Menu {
    let both = |heading: &'static str| {
        let files = Picked::from("Upload files").icon(Icon::File).heading(heading);
        [files, Picked::from("Upload folder").icon(Icon::Folder)]
    };
    let [files, folders] = both("Organize automatically");
    let (mut options, mut ways) = (Vec::new(), Vec::new());
    if is_ready {
        options.extend([files, folders]);
        ways.extend([(Goes::Organized, Wanted::Files), (Goes::Organized, Wanted::Folder)]);
    }
    let [files, folders] = both(if is_here { "To this folder" } else { "To your private files" });
    options.extend([if is_ready { files.divided() } else { files }, folders]);
    ways.extend([(folder.into(), Wanted::Files), (folder.into(), Wanted::Folder)]);
    menu("upload-menu", arrow(), Anchor::TopRight, options, move |index, window, cx| {
        let (goes, wanted) = ways[index];
        ask_for(uploads.clone(), goes, wanted, window, cx);
    })
}

/// The same from the keyboard and from other places in the app.
pub fn ask_for_photos(uploads: Entity<Uploads>, window: &mut Window, cx: &mut App) {
    if Organizer::is_ready(cx) {
        return ask_for(uploads, Goes::Organized, Wanted::Photos, window, cx);
    }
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

pub fn ask_for(uploads: Entity<Uploads>, goes: impl Into<Goes>, wanted: Wanted, window: &Window, cx: &mut App) {
    let goes = goes.into();
    let asked: Pin<Box<dyn Future<Output = Vec<PathBuf>>>> = match wanted {
        Wanted::Photos => Box::pin(ask_files("Upload photos and videos", Some(PHOTOS), window)),
        Wanted::Files => Box::pin(ask_files("Upload files", None, window)),
        Wanted::Folder => Box::pin(ask_folders("Upload folders", window)),
    };
    cx.spawn(async move |cx| {
        let paths = asked.await;
        if !paths.is_empty() {
            uploads.update(cx, |uploads, cx| uploads.add(paths, goes, wanted == Wanted::Photos, cx));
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
