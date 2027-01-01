//! A page does not get to the disk. The browser asks people which files they mean, and hands over what is in them, see
//! `hub_disk`.

use std::{io::ErrorKind::Unsupported, path::Path};

use hub_protocol::{Audience, Destination, File, SameName};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Progress, SentFile, Session};

fn no_disk<T>() -> Result<T, Error> {
    Err(std::io::Error::from(Unsupported).into())
}

impl Session {
    /// Uploads a file that somebody has picked.
    pub async fn upload(
        &self,
        path: &Path,
        space: Audience,
        parent: Option<Uuid>,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        Self::upload_picked(path, async |name, content| self.add_content(space, parent, name, content).await, progress)
            .await
    }

    /// The same where the folder may have a file of this name already.
    pub async fn upload_to(
        &self,
        path: &Path,
        to: Destination,
        same_name: SameName,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        let to = (to.space, to.parent);
        let add = async |name, content| self.send_content(to, name, None, false, same_name, content).await;
        Self::upload_picked(path, add, progress).await
    }

    /// The same without saying where it belongs. It stays private until the assistant has found a place for it.
    pub async fn upload_unsorted(&self, path: &Path, progress: impl FnMut(Progress)) -> Result<File, Error> {
        Self::upload_picked(path, async |name, content| self.add_unsorted(name, content).await, progress).await
    }

    async fn upload_picked(
        path: &Path,
        add: impl AsyncFnOnce(String, Vec<u8>) -> Result<File, Error>,
        mut progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let content = hub_disk::read(path).await?;
        let total = content.len() as u64;
        progress(Progress { sent: 0, total });
        let file = add(name, content).await?;
        progress(Progress { sent: total, total });
        Ok(file)
    }

    /// Uploads a backup of Home Assistant and says which one it is on the hub, see
    /// [`look_into_backup`](Self::look_into_backup). `progress` learns that at once.
    pub async fn upload_backup(&self, path: &Path, mut progress: impl FnMut(Uuid, Progress)) -> Result<Uuid, Error> {
        let content = bytes::Bytes::from(hub_disk::read(path).await?);
        let mut sending = self.begin_backup(content.len() as u64).await?;
        while let Some((offset, length)) = sending.next() {
            progress(sending.id, sending.progress());
            self.send_piece(&mut sending, content.slice(offset as usize..(offset + length) as usize)).await?;
        }
        progress(sending.id, sending.progress());
        Ok(sending.id)
    }

    /// Brings a file here, or to the downloads.
    pub async fn download(&self, id: Uuid, to: &Path) -> Result<(), Error> {
        let response = self.send_large(Method::GET, &format!("/files/{id}/content"), |request| request).await?;
        Ok(hub_disk::write(to, response.bytes().await?).await?)
    }

    pub async fn send_chat_file(
        &self,
        _: Uuid,
        _: &Path,
        _: impl Fn(u64) + Clone + Send + Sync + 'static,
    ) -> Result<SentFile, Error> {
        no_disk()
    }

    pub async fn save_chat_file(&self, _: Uuid, _: &SentFile, _: &Path) -> Result<(), Error> {
        no_disk()
    }
}

pub(crate) async fn create_folder(_: &Path) -> Result<(), Error> {
    no_disk()
}
