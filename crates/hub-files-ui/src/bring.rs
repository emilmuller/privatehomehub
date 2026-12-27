//! Uploads for another part of the app, which has to know what became of them.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::FutureExt;
use gpui_kit::{App, SharedString, Task};
use hub_app::{Account, Deed, Front, Live, LiveAbout, Says, Spot, did_not_work, end_live, failure, online, show_live};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Destination, NewFolder,
        ai::{AiMaySee, AiSees},
    },
};
use hub_ui::Icon;
use uuid::Uuid;

use crate::{
    document, files,
    organizer::Organizer,
    uploads::{Goes, all_in, organized_in, same_name},
};

/// Uploads files and folders into the folder that lies there, such as `["Projects", "Garden"]`, and makes it if there is
/// none. The answer has what lies in it now, without what is in the folders. Folders with nothing in them are left out.
pub fn upload_into(
    folder: Vec<String>,
    space: Audience,
    paths: Vec<PathBuf>,
    cx: &App,
) -> Task<Result<Vec<Uuid>, Error>> {
    let session = Account::session(cx);
    online(cx, async move {
        let target = make_all(&session, folder, space).await?;
        let mut arrived = Vec::new();
        for path in paths {
            arrived.extend(upload_to(&session, path, target, |_| {}).await?);
        }
        Ok(arrived)
    })
}

/// The same for a single file or folder. `share` hears how much of it is on the hub, from 0 to 1.
pub fn upload_one_into(
    folder: Vec<String>,
    space: Audience,
    path: PathBuf,
    share: impl FnMut(f32) + Send + 'static,
    cx: &App,
) -> Task<Result<Option<Uuid>, Error>> {
    let session = Account::session(cx);
    online(cx, async move {
        let target = make_all(&session, folder, space).await?;
        upload_to(&session, path, target, share).await
    })
}

async fn make_all(session: &Session, folder: Vec<String>, space: Audience) -> Result<Destination, Error> {
    let mut within = None;
    for name in folder {
        within = Some(folder_called(session, name, space, within, false).await?);
    }
    Ok(Destination { space, parent: within })
}

/// Uploads a file, or a folder with all that is in it. Nothing for a folder without any files.
async fn upload_to(
    session: &Session,
    path: PathBuf,
    target: Destination,
    mut share: impl FnMut(f32),
) -> Result<Option<Uuid>, Error> {
    let Destination { space, parent } = target;
    if !path.is_dir() {
        let said = |now: hub_client::Progress| share(now.sent as f32 / now.total.max(1) as f32);
        return Ok(Some(upload_quietly(session, &path, target, said).await?));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut found: Vec<(PathBuf, Destination)> = Vec::new();
    all_in(session, path, target, &mut found).await?;
    if found.is_empty() {
        return Ok(None);
    }
    let count = found.len() as f32;
    for (index, (path, target)) in found.into_iter().enumerate() {
        upload_quietly(session, &path, target, |_| {}).await?;
        share((index + 1) as f32 / count);
    }
    Ok(Some(folder_called(session, name, space, parent, false).await?))
}

/// Nobody is asked about a file of that name that is there already, so both stay.
async fn upload_quietly(
    session: &Session,
    path: &Path,
    target: Destination,
    progress: impl FnMut(hub_client::Progress),
) -> Result<Uuid, Error> {
    let goes = Goes::To(target);
    Ok(goes.upload(session, path, same_name(path, goes, false), progress).await?.id)
}

/// The folder of that name, which is made if there is none.
async fn folder_called(
    session: &Session,
    name: String,
    space: Audience,
    parent: Option<Uuid>,
    keep_out_of_photos: bool,
) -> Result<Uuid, Error> {
    Ok(session.folder_called(&NewFolder { space, parent, name, keep_out_of_photos }).await?.id)
}

/// Saves files and folders from this computer in the private files of whoever is signed in, for something that is in no
/// window. In the pill they see how far that is and where it all is after that. `folder` is made if there is none, and
/// what is in it is not among the photos. Without one, the assistant finds a place for them.
pub fn save(paths: Vec<PathBuf>, folder: Option<&'static str>, cx: &mut App) {
    let Some(first) = paths.first().cloned() else { return };
    let id = SharedString::from(format!("save {}", first.display()));
    let name = if paths.len() == 1 { name_of(&first) } else { format!("{} files", paths.len()) };
    let session = Account::session(cx);
    let user = cx.global::<Account>().me.user_id;
    let is_theirs = move |cx: &App| Account::is_in(cx) && cx.global::<Account>().me.user_id == user;
    let (sent, total) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let mut answer = online(cx, {
        let (sent, total, paths) = (sent.clone(), total.clone(), paths.clone());
        async move { bring(&session, paths, folder, &sent, &total).await }
    });
    cx.spawn(async move |cx| {
        loop {
            let (sent, total) = (sent.load(Ordering::Relaxed), total.load(Ordering::Relaxed));
            let share = (total > 0).then(|| (sent as f32 / total as f32).min(1.));
            let live = Live {
                short: share.map_or_else(|| "…".into(), |share| format!("{:.0} %", share * 100.).into()),
                stays: true,
                ..Live::new(
                    id.clone(),
                    LiveAbout::Progress,
                    Front::Share(share),
                    Says::openly("Uploading", &name),
                    |_| {},
                )
            };
            let goes_on = cx.update(|cx| {
                let is_theirs = is_theirs(cx);
                if is_theirs {
                    show_live(live, cx);
                }
                is_theirs
            });
            // Whoever left takes their files along.
            if !goes_on {
                return;
            }
            let wait = cx.background_executor().timer(Duration::from_millis(150));
            futures::select_biased! {
                answer = (&mut answer).fuse() => {
                    return cx.update(|cx| {
                        if !is_theirs(cx) {
                            return;
                        }
                        match answer {
                            Ok(Saved::Unsorted { files, folders }) => {
                                end_live(&id, cx);
                                Organizer::of(cx).update(cx, |organizer, cx| {
                                    organizer.add(files, cx);
                                    organizer.organize(folders, cx);
                                });
                            }
                            Ok(Saved::At(saved)) => show_live(ended(id, name, paths, folder, Ok(saved), cx), cx),
                            Err(error) => show_live(ended(id, name, paths, folder, Err(error), cx), cx),
                        }
                    });
                }
                () = wait.fuse() => {}
            }
        }
    })
    .detach();
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// What the pill says once it has ended, one way or the other.
fn ended(
    id: SharedString,
    name: String,
    paths: Vec<PathBuf>,
    folder: Option<&'static str>,
    answer: Result<Option<Uuid>, Error>,
    cx: &mut App,
) -> Live {
    match answer {
        Ok(saved) => {
            let place = folder.map_or_else(|| name.clone(), |folder| format!("{folder} › {name}"));
            let open = move |cx: &mut App| {
                if let Some(saved) = saved {
                    open_by_id(saved, cx);
                }
            };
            let says = Says::openly("Saved to Files", place);
            Live { stage: 1, ..Live::new(id, LiveAbout::Progress, Front::Icon(Icon::Success), says, open) }
        }
        Err(error) => {
            let says = Says::openly(format!("Couldn't upload {name}"), failure(&error, cx));
            let again = {
                let paths = paths.clone();
                move |cx: &mut App| save(paths.clone(), folder, cx)
            };
            Live {
                stage: 2,
                short: "Failed".into(),
                stays: true,
                deeds: vec![Deed { name: "Try again".into(), icon: None, then: std::rc::Rc::new(again.clone()) }],
                ..Live::new(id, LiveAbout::Progress, Front::Icon(Icon::Error), says, again)
            }
        }
    }
}

/// What became of it.
enum Saved {
    /// What to show: the only file, or where they are.
    At(Option<Uuid>),
    /// The assistant is to find a place for these.
    Unsorted { files: Vec<Uuid>, folders: Vec<Uuid> },
}

/// Whether the AI may read what somebody uploads. There is no window to ask in.
async fn may_organize(session: &Session) -> bool {
    let may = |one: &AiMaySee| one.what == AiSees::Uploads && one.model.is_some() && one.allowed;
    session.ai().may_see().await.is_ok_and(|all| all.iter().any(may))
}

async fn bring(
    session: &Session,
    paths: Vec<PathBuf>,
    folder: Option<&str>,
    sent: &AtomicU64,
    total: &AtomicU64,
) -> Result<Saved, Error> {
    let space = Audience::Private;
    let is_organized = folder.is_none() && may_organize(session).await;
    let within = match folder {
        Some(name) => Some(folder_called(session, name.to_owned(), space, None, true).await?),
        None => None,
    };
    let (mut found, mut folders) = (Vec::new(), Vec::new());
    for path in paths {
        match is_organized {
            true if path.is_dir() => organized_in(session, path, &mut found, &mut folders).await?,
            true => found.push((path, Goes::Organized)),
            false => all_in(session, path, Destination { space, parent: within }, &mut found).await?,
        }
    }
    for (path, _) in &found {
        total.fetch_add(hub_disk::size(path).await.unwrap_or_default(), Ordering::Relaxed);
    }
    let (mut before, mut saved) = (0, Vec::new());
    for (path, goes) in found {
        let progress = |progress: hub_client::Progress| sent.store(before + progress.sent, Ordering::Relaxed);
        let file = goes.upload(session, &path, same_name(&path, goes, false), progress).await?.id;
        // The others are in folders, which are organized as a whole.
        if !is_organized || goes == Goes::Organized {
            saved.push(file);
        }
        before += hub_disk::size(&path).await.unwrap_or_default();
    }
    if is_organized {
        return Ok(Saved::Unsorted { files: saved, folders });
    }
    Ok(Saved::At(if saved.len() == 1 { saved.pop() } else { within }))
}

/// Opens a file, a photo or a folder of the hub from anywhere in the app.
pub fn open_by_id(id: Uuid, cx: &mut App) {
    open_at(id, None, cx);
}

/// The same, at a place in it if it is a document that has pages.
pub fn open_at(id: Uuid, spot: Option<Spot>, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.file(id).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(file) if document::has_pages(&file) => document::open(&file, spot, cx),
            Ok(file) => files::open_from_anywhere(&file, cx),
            Err(error) => did_not_work("Couldn't open the file.", &error, cx),
        });
    })
    .detach();
}
