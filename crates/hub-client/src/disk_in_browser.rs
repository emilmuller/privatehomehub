//! A page does not get to the disk. The browser asks people which files they mean, and hands over what is in them.

use std::{io::ErrorKind::Unsupported, path::Path};

use hub_protocol::{Audience, File};
use uuid::Uuid;

use crate::{Error, Progress, SentFile, Session};

fn no_disk<T>() -> Result<T, Error> {
    Err(std::io::Error::from(Unsupported).into())
}

impl Session {
    pub async fn upload(&self, _: &Path, _: Audience, _: Option<Uuid>, _: impl FnMut(Progress)) -> Result<File, Error> {
        no_disk()
    }

    pub async fn download(&self, _: Uuid, _: &Path) -> Result<(), Error> {
        no_disk()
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
