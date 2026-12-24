//! Small menus that several places share.

use std::{path::PathBuf, pin::Pin};

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, ElementId, Entity, Window};
use hub_app::{Account, ask_files, ask_folders, failure, online};
use hub_client::protocol::{Album, NewAlbum, Person, Space};
use hub_ui::{Button, Icon, Kind, Picked, close_dialog, menu};
pub use hub_ui::{NameForm, ask_name};
use uuid::Uuid;

use crate::uploads::{PHOTOS, Target, Uploads};

/// Asks for files and who may see them.
/// `short` is for where there is no room for words.
pub fn upload_button(uploads: Entity<Uploads>, short: bool) -> impl IntoElement {
    let trigger = match short {
        true => Button::icon_only("upload", Icon::Upload, "Add photos"),
        false => Button::new("upload", "Add photos").icon(Icon::Upload).primary(),
    };
    let options =
        vec![Picked::from("For everyone at home").icon(Icon::People), Picked::from("Only for me").icon(Icon::Lock)];
    menu("upload-menu", trigger, Anchor::TopRight, options, move |index, window, cx| {
        let space = if index == 0 { Space::Household } else { Space::Private };
        ask_for(uploads.clone(), Target { space, folder: None }, Wanted::Photos, window, cx);
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wanted {
    Photos,
    Files,
    Folder,
}

pub fn ask_for(uploads: Entity<Uploads>, target: Target, wanted: Wanted, window: &Window, cx: &mut App) {
    let asked: Pin<Box<dyn Future<Output = Vec<PathBuf>>>> = match wanted {
        Wanted::Photos => Box::pin(ask_files("Bring home photos and videos", Some(PHOTOS), window)),
        Wanted::Files => Box::pin(ask_files("Bring home files", None, window)),
        Wanted::Folder => Box::pin(ask_folders("Bring home folders", window)),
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
    space: Space,
    on_pick: impl Fn(Uuid, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let albums: Vec<Album> = albums.into_iter().filter(|album| album.space == space && album.home.is_none()).collect();
    let mut options = vec![Picked::from("New album…").icon(Icon::Add)];
    options.extend(albums.iter().enumerate().map(|(index, album)| {
        let option = Picked::from(album.name.clone()).icon(Icon::Album);
        if index == 0 { option.divided() } else { option }
    }));
    let on_pick = std::rc::Rc::new(on_pick);
    menu(id, trigger, Anchor::BottomCenter, options, move |index, window, cx| {
        match index.checked_sub(1).and_then(|index| albums.get(index)) {
            Some(album) => on_pick(album.id, window, cx),
            None => {
                let on_pick = on_pick.clone();
                let form = move |window: &mut Window, cx: &mut Context<NameForm>| {
                    NameForm::new("Name", "Create", window, cx, move |name, window, cx| {
                        let session = Account::session(cx);
                        let on_pick = on_pick.clone();
                        let made = online(cx, async move { session.create_album(&NewAlbum { space, name }).await });
                        window
                            .spawn(cx, async move |cx| {
                                let made = made.await;
                                cx.update(|window, cx| match made {
                                    Ok(album) => {
                                        close_dialog(window, cx);
                                        on_pick(album.id, window, cx);
                                    }
                                    Err(error) => {
                                        failure(&error, cx);
                                        close_dialog(window, cx);
                                    }
                                })
                            })
                            .detach();
                    })
                };
                ask_name("New album", form, window, cx);
            }
        }
    })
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
