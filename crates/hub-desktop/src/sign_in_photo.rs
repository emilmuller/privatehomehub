//! The photo that somebody chose as their background, for as long as nobody is signed in. The hub doesn't show a photo to
//! someone it doesn't know, so there is a copy on this computer. Everyone in front of it can see that photo, which the page
//! where they choose it says.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use gpui_kit::{App, Global, Task};
use hub_app::{Account, HomeBackground, folder_of, online};
use hub_client::{
    Error, Session,
    protocol::{HomePhoto, PreviewSize, background::Background},
};
use hub_ui::{BackdropPhoto, for_screen};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// In the folder of whoever chose it, so that it goes together with their account.
const PICTURE: &str = "background.jpg";
const ABOUT: &str = "background.json";

#[derive(Serialize, Deserialize)]
struct About {
    photo: Uuid,
    /// See [`BackdropPhoto::people`].
    people: Option<f32>,
}

/// The background that the copy on this computer is right for, and whose it is.
struct Saved {
    of: Option<(Background, Uuid)>,
    _saving: Task<()>,
}

impl Global for Saved {}

/// Keeps the copy right from now on. It is made once whenever the app runs, because a photo can be edited.
pub fn init(cx: &mut App) {
    cx.set_global(Saved { of: None, _saving: Task::ready(()) });
    cx.observe_global::<HomeBackground>(follow).detach();
    // Somebody else came in.
    cx.observe_global::<Account>(follow).detach();
}

fn follow(cx: &mut App) {
    let Some(background) = HomeBackground::mine(cx) else { return };
    let account = cx.global::<Account>().me.user_id;
    let Some(folder) = folder_of(account).filter(|_| cx.global::<Saved>().of != Some((background, account))) else {
        return;
    };
    let session = Account::session(cx);
    let work = online(cx, async move {
        match background {
            Background::Photo(photo) => save(&session, photo, &folder).await,
            Background::PhotoOfTheDay | Background::Scene(_) => remove(&folder).map_err(|error| error.to_string()),
        }
    });
    let done = cx.spawn(async move |cx| {
        if let Err(error) = work.await {
            tracing::warn!(error, "the photo for the sign-in could not be saved");
            // The next time that there is any news about it, it is tried again.
            cx.update(|cx| cx.global_mut::<Saved>().of = None);
        }
    });
    *cx.global_mut::<Saved>() = Saved { of: Some((background, account)), _saving: done };
}

async fn save(session: &Session, photo: Uuid, folder: &Path) -> Result<(), String> {
    let get = async {
        let photos = session.photos_of_the_day(Some(photo)).await?.photos;
        // It may be in the trash.
        let Some(HomePhoto { faces, .. }) = photos.into_iter().find(|it| it.photo.id == photo) else { return Ok(None) };
        Ok::<_, Error>(Some((session.preview(photo, PreviewSize::Screen).await?, faces)))
    };
    let Some((picture, people)) = get.await.map_err(|error| error.to_string())? else {
        return remove(folder).map_err(|error| error.to_string());
    };
    let write = || {
        fs::create_dir_all(folder)?;
        // The other one may be a picture of something else, and without this file nobody looks at it.
        remove(folder)?;
        fs::write(folder.join(PICTURE), &picture)?;
        fs::write(folder.join(ABOUT), serde_json::to_vec(&About { photo, people })?)
    };
    write().map_err(|error| error.to_string())
}

fn remove(folder: &Path) -> io::Result<()> {
    for name in [ABOUT, PICTURE] {
        match fs::remove_file(folder.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Reads the copy, if whoever was here last has a photo of their own as the background.
pub fn load(cx: &App) -> Option<Task<Option<BackdropPhoto>>> {
    let Background::Photo(photo) = HomeBackground::get(cx) else { return None };
    let folder = folder_of(HomeBackground::of(cx)?)?;
    Some(cx.background_executor().spawn(async move { read(photo, folder) }))
}

fn read(photo: Uuid, folder: PathBuf) -> Option<BackdropPhoto> {
    let about: About = serde_json::from_slice(&fs::read(folder.join(ABOUT)).ok()?).ok()?;
    let picture = image::open(folder.join(PICTURE)).ok().filter(|_| about.photo == photo)?;
    Some(BackdropPhoto { photo, picture: for_screen(picture.into_rgba8()), people: about.people })
}
