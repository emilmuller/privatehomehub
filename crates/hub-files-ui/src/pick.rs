//! Small menus that several places share.

use std::{path::PathBuf, pin::Pin, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, ElementId, Entity, Pixels, Point, Window, point, px};
use hub_app::{Account, ask_files, ask_folders, failure, online};
use hub_client::protocol::{Album, Audience, NewAlbum, Person};
use hub_ui::{Button, Icon, Kind, Picked, close_dialog, menu, open_menu};
pub use hub_ui::{NameForm, ask_name};
use uuid::Uuid;

use crate::uploads::{PHOTOS, Target, Uploads};

/// Asks for files and who may see them.
pub fn upload_button(uploads: Entity<Uploads>) -> impl IntoElement {
    let trigger = Button::new("upload", "Upload photos").icon(Icon::Upload).primary().folds();
    menu("upload-menu", trigger, Anchor::TopRight, for_whom(), move |index, window, cx| {
        photos_for(index, uploads.clone(), window, cx);
    })
}

/// The same from the keyboard and from other places in the app.
pub fn ask_for_photos(uploads: Entity<Uploads>, window: &mut Window, cx: &mut App) {
    // Under the button, which is beside those of the window.
    let place = point(window.viewport_size().width - px(300.), px(44.));
    open_menu(place, for_whom(), move |index, window, cx| photos_for(index, uploads.clone(), window, cx), window, cx);
}

fn for_whom() -> Vec<Picked> {
    vec![Picked::from("Everyone at home").icon(Icon::People), Picked::from("Private").icon(Icon::Lock)]
}

/// For an answer to [`for_whom`].
fn space_of(index: usize) -> Audience {
    if index == 0 { Audience::Home } else { Audience::Private }
}

fn photos_for(index: usize, uploads: Entity<Uploads>, window: &Window, cx: &mut App) {
    ask_for(uploads, Target { space: space_of(index), folder: None }, Wanted::Photos, window, cx);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wanted {
    Photos,
    Files,
    Folder,
}

pub fn ask_for(uploads: Entity<Uploads>, target: Target, wanted: Wanted, window: &Window, cx: &mut App) {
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
    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
        let on_made = on_made.clone();
        new_album(space_of(index), move |album, window, cx| on_made(album, window, cx), window, cx);
    };
    open_menu(at, for_whom(), pick, window, cx);
}

fn new_album(
    space: Audience,
    on_made: impl Fn(Uuid, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_made = Rc::new(on_made);
    let form = move |window: &mut Window, cx: &mut Context<NameForm>| {
        NameForm::new("Name", "Create", window, cx, move |name, window, cx| {
            let session = Account::session(cx);
            let on_made = on_made.clone();
            let made = online(cx, async move { session.create_album(&NewAlbum { space, name }).await });
            window
                .spawn(cx, async move |cx| {
                    let made = made.await;
                    cx.update(|window, cx| {
                        close_dialog(window, cx);
                        match made {
                            Ok(album) => on_made(album.id, window, cx),
                            Err(error) => drop(failure(&error, cx)),
                        }
                    })
                })
                .detach();
        })
    };
    ask_name("New album", form, window, cx);
}

pub fn person(
    id: impl Into<ElementId>,
    trigger: Button,
    people: Vec<Person>,
    on_pick: impl Fn(Person, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let options = people.iter().map(|person| Picked::from(person.name.clone()).icon(Icon::Person)).collect();
    menu(id, trigger, Anchor::BottomCenter, options, move |index, window, cx| {
        on_pick(people[index].clone(), window, cx);
    })
}

pub fn quiet(id: &'static str, label: &'static str, icon: Icon) -> Button {
    Button::new(id, label).icon(icon).kind(Kind::Subtle)
}
