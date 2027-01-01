//! Moving a home from Home Assistant to the hub, see `importing.rs` in `hub-rules`.

use std::time::Duration;

use bytes::Bytes;
use hub_protocol::house::{Automation, FinishImport, ImportState, InBackup, NewImport, WaitingAutomation};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Progress, Session, files::PIECE, hub::read};

const RETRIES: u32 = 5;

/// A backup on its way to the hub.
pub(crate) struct Sending {
    /// Whoever [cancels](Session::cancel_import) the import with this id ends it.
    pub id: Uuid,
    offset: u64,
    size: u64,
    failures: u32,
}

impl Sending {
    pub fn progress(&self) -> Progress {
        Progress { sent: self.offset, total: self.size }
    }

    /// Where the next piece begins and how long it is, until all of them have arrived.
    pub fn next(&self) -> Option<(u64, u64)> {
        (self.offset < self.size).then(|| (self.offset, PIECE.min(self.size - self.offset)))
    }
}

impl Session {
    /// What Home Assistant did automatically and nobody has set up here yet. Follow the topic
    /// [`OLD_AUTOMATIONS`](hub_protocol::house::OLD_AUTOMATIONS).
    pub async fn waiting_automations(&self) -> Result<Vec<WaitingAutomation>, Error> {
        self.get("/house/automations/old").await
    }

    /// Has the hub make an automation of one that it [understands](WaitingAutomation::does) itself.
    pub async fn set_up_waiting_automation(&self, id: Uuid) -> Result<Automation, Error> {
        self.post(&format!("/house/automations/old/{id}/set-up"), &()).await
    }

    /// Nobody wants it here.
    pub async fn dismiss_waiting_automation(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/house/automations/old/{id}"), |request| request).await.map(drop)
    }

    /// Begins to upload a backup of Home Assistant that is this long, piece by piece with [`send_piece`](Self::send_piece).
    pub(crate) async fn begin_backup(&self, size: u64) -> Result<Sending, Error> {
        let ImportState { id, offset } = self.post("/house/import", &NewImport { size }).await?;
        Ok(Sending { id, offset, size, failures: 0 })
    }

    /// Sends the [next](Sending::next) piece. Survives lost connections of up to a minute: that piece is then the next one
    /// again.
    pub(crate) async fn send_piece(&self, sending: &mut Sending, piece: Bytes) -> Result<(), Error> {
        let path = format!("/house/import/{}?offset={}", sending.id, sending.offset);
        match self.send_large(Method::PATCH, &path, |request| request.body(piece.clone())).await {
            Ok(response) => {
                // Part of an earlier try may have arrived.
                let state: ImportState = read(response).await?;
                sending.failures = if state.offset > sending.offset { 0 } else { sending.failures + 1 };
                sending.offset = state.offset;
            }
            Err(Error::Unreachable) => sending.failures += 1,
            Err(error) => return Err(error),
        }
        if sending.failures > RETRIES {
            return Err(Error::Unreachable);
        }
        if sending.failures > 0 {
            hub_tasks::sleep(Duration::from_secs(1 << sending.failures)).await;
        }
        Ok(())
    }

    /// What there is in the backup. That can take a minute.
    pub async fn look_into_backup(&self, id: Uuid) -> Result<InBackup, Error> {
        read(self.send_large(Method::POST, &format!("/house/import/{id}/look"), |request| request).await?).await
    }

    /// Takes over the devices, the network and the history, puts the automations into the list, and adds the plugins that
    /// the backup has a sign-in for. Says how that went.
    pub async fn finish_import(&self, id: Uuid, chosen: &FinishImport) -> Result<InBackup, Error> {
        let path = format!("/house/import/{id}/finish");
        read(self.send_large(Method::POST, &path, |request| request.json(chosen)).await?).await
    }

    /// Deletes the backup from the hub again.
    pub async fn cancel_import(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/house/import/{id}"), |request| request).await.map(drop)
    }
}
