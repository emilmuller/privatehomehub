//! Files on their way between the hub and a computer of the person, however large. The hub asks the computer to fetch one
//! or to send one, and names a parcel. Only that computer can open it, and only until the file has arrived. So a computer
//! never gets to see more of the hub than what somebody has given it.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::body::{Body, Bytes};
use hub_files::{FilesError, Viewer};
use hub_protocol::{
    Audience, Kept, NewUpload, UploadState,
    ai::{
        Computer,
        computers::{Ask, FileKnown},
    },
};
use parking_lot::Mutex;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    account::Account,
    computers::{NotDone, understood},
};

/// Slower networks than this are none, in bytes a second.
const SLOWEST: u64 = 500_000;

#[derive(Default)]
pub struct Parcels(Mutex<HashMap<Uuid, Parcel>>);

#[derive(Clone)]
struct Parcel {
    /// The computer that it is for, or that it comes from.
    device: Uuid,
    size: u64,
    load: Load,
}

#[derive(Clone)]
pub enum Load {
    /// Something that is not among the files of the hub, such as a picture in a conversation.
    Loose(Bytes),
    File(Viewer, Uuid),
    /// It becomes this upload.
    Upload(Viewer, Uuid),
}

/// Takes the parcel back as soon as nobody waits for it any more.
struct OnTheWay<'a>(&'a Parcels, Uuid);

impl Drop for OnTheWay<'_> {
    fn drop(&mut self) {
        self.0.0.lock().remove(&self.1);
    }
}

impl Parcels {
    fn pack(&self, device: Uuid, size: u64, load: Load) -> OnTheWay<'_> {
        let id = Uuid::new_v4();
        self.0.lock().insert(id, Parcel { device, size, load });
        OnTheWay(self, id)
    }

    /// How long it may take at most.
    pub fn takes(&self, id: Uuid) -> Duration {
        Duration::from_secs(self.0.lock().get(&id).map_or(0, |parcel| parcel.size / SLOWEST))
    }

    fn open(&self, id: Uuid, device: Uuid) -> Option<Parcel> {
        self.0.lock().get(&id).filter(|parcel| parcel.device == device).cloned()
    }
}

impl Account {
    /// Puts a file into a folder on a computer, or into one below that, such as `Weekly menu/scripts`. Returns the way to it
    /// from there.
    pub async fn bring(
        self: &Arc<Self>,
        computer: &Computer,
        within: &str,
        name: &str,
        size: u64,
        load: Load,
    ) -> Result<String, NotDone> {
        let parcel = self.computers.parcels.pack(computer.device_id, size, load);
        let ask =
            Ask::Fetch { folder: computer.folder.clone(), within: within.into(), name: name.into(), parcel: parcel.1 };
        Ok(understood(self.ask_computer(computer.device_id, ask).await?)?)
    }

    /// Takes a file from a folder on a computer and keeps it among the files of the hub, see [`hub_files::Files::keep`].
    pub async fn keep_from(
        self: &Arc<Self>,
        device: Uuid,
        folder: &str,
        path: &str,
        viewer: &Viewer,
    ) -> Result<Kept, NotDone> {
        let files = &self.hub.files;
        let ask = Ask::Measure { folder: folder.into(), path: path.into() };
        let FileKnown { name, size, content } = understood(self.ask_computer(device, ask).await?)?;
        if let Some(file) = files.with_content(viewer, &content.0).await.map_err(refused)? {
            return Ok(Kept { file, was_there: true });
        }
        let is_new = |file| Kept { file, was_there: false };
        let new = NewUpload {
            space: Audience::Private,
            parent: None,
            name,
            mime: "application/octet-stream".into(),
            size,
            content,
            modified_at: None,
            replaces: None,
            history: None,
            unsorted: true,
        };
        let upload = match files.begin_upload(viewer, new).await.map_err(refused)? {
            UploadState::Done(file) => return Ok(is_new(*file)),
            UploadState::Send { upload, .. } => upload,
            UploadState::Deleted => return Err(NotDone::Wrong(FilesError::NotFound.to_string())),
        };
        let parcel = self.computers.parcels.pack(device, size, Load::Upload(viewer.clone(), upload));
        let ask = Ask::Send { folder: folder.into(), path: path.into(), parcel: parcel.1 };
        let sent: Result<Value, NotDone> = self.ask_computer(device, ask).await;
        if let Err(error) = sent {
            let _ = files.cancel_upload(viewer, upload).await;
            return Err(error);
        }
        files.finish_upload(viewer, upload).await.map(is_new).map_err(refused)
    }

    /// What is in a parcel for this computer. None if there is no such parcel for it.
    pub async fn unpack(self: &Arc<Self>, device: Uuid, id: Uuid) -> Option<Result<Body, FilesError>> {
        let Parcel { size, load, .. } = self.computers.parcels.open(id, device)?;
        match load {
            Load::Loose(bytes) => Some(Ok(bytes.into())),
            Load::File(viewer, file) => {
                Some(self.hub.files.content(&viewer, file, 0..size, None).await.map(Body::from_stream))
            }
            Load::Upload(..) => None,
        }
    }

    /// Fills the parcel that this computer was asked for.
    pub async fn fill(self: &Arc<Self>, device: Uuid, id: Uuid, body: Body) -> Option<Result<(), FilesError>> {
        let Load::Upload(viewer, upload) = self.computers.parcels.open(id, device)?.load else { return None };
        Some(self.hub.files.receive(&viewer, upload, 0, body.into_data_stream()).await.map(drop))
    }
}

fn refused(error: FilesError) -> NotDone {
    use FilesError::{BadRequest, Conflict, NotAllowed, NotFound};
    match error {
        NotFound | NotAllowed(_) | BadRequest(_) | Conflict => NotDone::Wrong(error.to_string()),
        other => NotDone::Hub(other.into()),
    }
}
