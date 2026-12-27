//! Small menus that several places share.

use std::{path::PathBuf, pin::Pin, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, ElementId, Entity, Pixels, Point, Window, point, px};
use hub_app::{AddWho, WhoPicked, ask_files, ask_folders, ask_for_whom, ask_hub, for_whom, who_can_see};
use hub_client::{
    Session,
    protocol::{Album, Audience, Destination, NewAlbum, Tagged, contacts::Is},
};
use hub_ui::{AskName, Button, Icon, Kind, Picked, Tools, menu};
use hub_views::people::Known;
use uuid::Uuid;

use crate::{
    organizer::Organizer,
    uploads::{Goes, PHOTOS, Uploads},
};

/// Uploads photos, and the assistant puts them where they belong. The arrow beside it is for whoever wants to choose who may
/// see them, which everyone has to where there is no AI.
pub fn upload_photos(uploads: Entity<Uploads>, cx: &mut App) -> Tools {
    let is_organized = Organizer::of(cx).read(cx).is_usual();
    let button = || Button::new("upload", "Upload photos").icon(Icon::Upload);
    let trigger = if is_organized { arrow() } else { button().primary() };
    let choose = {
        let uploads = uploads.clone();
        for_whom("upload-menu", trigger, cx, move |space, window, cx| photos_for(space, uploads.clone(), window, cx))
    };
    if !is_organized {
        return Tools::new().tool(choose);
    }
    let upload = button().on_click(move |_, window, cx| organize(uploads.clone(), PRIVATE, Wanted::Photos, window, cx));
    Tools::new().tool(upload).tool(choose)
}

fn arrow() -> Button {
    Button::icon_only("upload-choices", Icon::ChevronDown, "More upload options")
}

/// The same for files of any kind. `here` is the folder that somebody looks at, if things can be put into that. Without
/// room for a button of its own, the choices open from the first one.
pub fn upload_files(uploads: Entity<Uploads>, here: Option<Destination>, has_room: bool, cx: &mut App) -> Tools {
    let organizer = Organizer::of(cx);
    let (is_there, is_usual) = (organizer.read(cx).is_there(), organizer.read(cx).is_usual());
    let folder = here.unwrap_or(PRIVATE);
    let button = Button::new("upload", "Upload").icon(Icon::Upload);
    let upload = {
        let uploads = uploads.clone();
        let where_to = match (is_usual, here) {
            (true, _) => "Your assistant finds the right folder",
            (false, Some(_)) => "To this folder",
            (false, None) => "To your private files",
        };
        button.explained(where_to).on_click(move |_, window, cx| match is_usual {
            true => organize(uploads.clone(), folder, Wanted::Files, window, cx),
            false => ask_for(uploads.clone(), folder, Wanted::Files, window, cx),
        })
    };
    let both = |heading: &'static str| {
        let files = Picked::from("Upload files").icon(Icon::File).heading(heading);
        [files, Picked::from("Upload folder").icon(Icon::Folder)]
    };
    let [files, folders] = both(if here.is_some() { "To this folder" } else { "To your private files" });
    let options = match is_there {
        true => both("Organize automatically").into_iter().chain([files.divided(), folders]).collect(),
        false => vec![files, folders],
    };
    let opens = if has_room { arrow() } else { Button::icon_only("upload", Icon::Upload, "Upload") };
    let choose = menu("upload-menu", opens, Anchor::TopRight, options, move |index, window, cx| {
        let wanted = if index % 2 == 0 { Wanted::Files } else { Wanted::Folder };
        match is_there && index < 2 {
            true => organize(uploads.clone(), folder, wanted, window, cx),
            false => ask_for(uploads.clone(), folder, wanted, window, cx),
        }
    });
    if !has_room {
        return Tools::new().tool(choose);
    }
    Tools::new().tool(upload).tool(choose)
}

const PRIVATE: Destination = Destination { space: Audience::Private, parent: None };

/// Asks for files that the assistant finds a place for. They go to `or` if the AI may not read them.
fn organize(uploads: Entity<Uploads>, or: Destination, wanted: Wanted, window: &mut Window, cx: &mut App) {
    let then = {
        let uploads = uploads.clone();
        move |window: &mut Window, cx: &mut App| ask_for(uploads.clone(), Goes::Organized, wanted, window, cx)
    };
    let or = move |window: &mut Window, cx: &mut App| ask_for(uploads.clone(), or, wanted, window, cx);
    Organizer::when_allowed(then, or, window, cx);
}

/// Asks for files from anywhere in the app.
pub fn ask_for_files(window: &mut Window, cx: &mut App) {
    let uploads = Uploads::of(cx);
    match Organizer::of(cx).read(cx).is_usual() {
        true => organize(uploads, PRIVATE, Wanted::Files, window, cx),
        false => ask_for(uploads, PRIVATE, Wanted::Files, window, cx),
    }
}

/// The same for photos, which others often may see as well.
pub fn ask_for_photos(uploads: Entity<Uploads>, window: &mut Window, cx: &mut App) {
    if Organizer::of(cx).read(cx).is_usual() {
        return organize(uploads, PRIVATE, Wanted::Photos, window, cx);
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
    let asks_in = window.window_handle();
    cx.spawn(async move |cx| {
        let paths = asked.await;
        if !paths.is_empty() {
            uploads.update(cx, |uploads, cx| uploads.add(paths, goes, wanted == Wanted::Photos, asks_in, cx));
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
    let who = who_can_see(space, "this album", cx);
    AskName::new("New album", "Name", "Create").hint(who).ask(make, then, window, cx);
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
    let add = cx.new(|cx| AddWho::new(button, anchor, without, window, cx).only(Is::Person, window, cx));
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
