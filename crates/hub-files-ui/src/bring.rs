//! Uploads for another part of the app, which has to know what became of them.

use std::path::PathBuf;

use gpui_kit::{App, Task};
use hub_app::{Account, failure, online};
use hub_client::{
    Error, Session,
    protocol::{Audience, NewFolder},
};
use uuid::Uuid;

use crate::{
    files,
    uploads::{Target, all_in},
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
        let mut within = None;
        for name in folder {
            within = Some(make(&session, name, space, within).await?);
        }
        let target = Target { space, folder: within };
        let mut arrived = Vec::new();
        for path in paths {
            if !path.is_dir() {
                arrived.push(session.upload(&path, space, within, |_| {}).await?.id);
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let mut found = Vec::new();
            all_in(&session, path, target, &mut found).await?;
            if found.is_empty() {
                continue;
            }
            for (path, target) in found {
                session.upload(&path, target.space, target.folder, |_| {}).await?;
            }
            // The hub answers with the one that is there.
            arrived.push(make(&session, name, space, within).await?);
        }
        Ok(arrived)
    })
}

async fn make(session: &Session, name: String, space: Audience, parent: Option<Uuid>) -> Result<Uuid, Error> {
    Ok(session.create_folder(&NewFolder { space, parent, name, keep_out_of_photos: false }).await?.id)
}

/// Opens a file, a photo or a folder of the hub from anywhere in the app.
pub fn open_by_id(id: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.file(id).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(file) => files::open_from_anywhere(&file, cx),
            Err(error) => drop(failure(&error, cx)),
        });
    })
    .detach();
}
