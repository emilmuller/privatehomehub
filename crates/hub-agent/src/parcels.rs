//! Files on their way between the hub and a computer of the person, however large. The hub asks the computer to fetch one
//! or to send one, and names a parcel. Only that computer can open it, and only until the file has arrived. So a computer
//! never gets to see more of the hub than what somebody has given it.

use std::{collections::HashMap, io, sync::Arc, time::Duration};

use axum::body::{Body, Bytes};
use futures::StreamExt;
use hub_files::{FilesError, Viewer};
use hub_protocol::{
    Audience, Kept, NewUpload, SameName, UploadState,
    ai::{
        Computer,
        computers::{Ask, FileKnown, FileToTake, FilesTaken, Step},
    },
};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;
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
    /// It goes on to another computer.
    Passage(Arc<Passage>),
}

type Piece = Result<Bytes, io::Error>;

/// Files on their way from one computer to another. They go through the hub as they come, and nothing of them stays here.
pub struct Passage {
    /// Says as well that something is coming.
    way_in: Mutex<Option<(oneshot::Sender<()>, mpsc::Sender<Piece>)>>,
    way_out: Mutex<Option<mpsc::Receiver<Piece>>>,
}

impl Passage {
    /// Also returns what says that something is coming.
    fn new() -> (Arc<Self>, oneshot::Receiver<()>) {
        /// Pieces that may wait here for the slower one of the two.
        const MOST_WAITING: usize = 16;
        let (pieces, way_out) = mpsc::channel(MOST_WAITING);
        let (begins, has_begun) = oneshot::channel();
        let (way_in, way_out) = (Mutex::new(Some((begins, pieces))), Mutex::new(Some(way_out)));
        (Arc::new(Self { way_in, way_out }), has_begun)
    }

    /// Passes on what comes in. If that breaks off, the other side hears it, and does not take it for the end.
    async fn pass(&self, body: Body) -> Option<Result<(), FilesError>> {
        let (begins, pieces) = self.way_in.lock().take()?;
        let _ = begins.send(());
        let mut body = body.into_data_stream();
        while let Some(piece) = body.next().await {
            let is_broken = piece.is_err();
            if pieces.send(piece.map_err(io::Error::other)).await.is_err() || is_broken {
                return Some(Err(FilesError::BadRequest("The other computer didn't take all of it".into())));
            }
        }
        Some(Ok(()))
    }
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
            same_name: SameName::Both,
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
            Load::Passage(passage) => {
                let way_out = passage.way_out.lock().take()?;
                Some(Ok(Body::from_stream(ReceiverStream::new(way_out))))
            }
            Load::Upload(..) => None,
        }
    }

    /// Fills the parcel that this computer was asked for.
    pub async fn fill(self: &Arc<Self>, device: Uuid, id: Uuid, body: Body) -> Option<Result<(), FilesError>> {
        match self.computers.parcels.open(id, device)?.load {
            Load::Upload(viewer, upload) => {
                Some(self.hub.files.receive(&viewer, upload, 0, body.into_data_stream()).await.map(drop))
            }
            Load::Passage(passage) => passage.pass(body).await,
            Load::Loose(_) | Load::File(..) => None,
        }
    }

    /// Makes a folder on one computer like one on another, as far as `files` say.
    pub async fn pass_on(
        self: &Arc<Self>,
        from: &Computer,
        to: &Computer,
        files: Vec<FileToTake>,
        size: u64,
        is_all_own: bool,
        step: Step,
    ) -> Result<FilesTaken, NotDone> {
        let paths: Vec<_> = files.iter().filter(|file| file.after.is_some()).map(|file| file.path.clone()).collect();
        let take = |parcel| async move {
            let ask = Ask::TakeFiles { folder: to.folder.clone(), files, parcel, is_all_own, step };
            Ok(understood(self.ask_computer(to.device_id, ask).await?)?)
        };
        if paths.is_empty() {
            return take(None).await;
        }
        let (passage, has_begun) = Passage::new();
        let parcels = &self.computers.parcels;
        let sent = parcels.pack(from.device_id, size, Load::Passage(passage.clone()));
        let arriving = parcels.pack(to.device_id, size, Load::Passage(passage));
        let send = async {
            let ask = Ask::SendFiles { folder: from.folder.clone(), paths, parcel: sent.1 };
            self.ask_computer(from.device_id, ask).await
        };
        let take = async {
            // Packing takes a moment, and until then there is nothing to wait for.
            has_begun.await.map_err(|_| NotDone::IsSilent(from.name.clone()))?;
            take(Some(arriving.1)).await
        };
        // If one of them can't, the other one stops.
        Ok(futures::try_join!(send, take)?.1)
    }
}

fn refused(error: FilesError) -> NotDone {
    use FilesError::{BadRequest, Conflict, NotAllowed, NotFound};
    match error {
        NotFound | NotAllowed(_) | BadRequest(_) | Conflict => NotDone::Wrong(error.to_string()),
        other => NotDone::Hub(other.into()),
    }
}
