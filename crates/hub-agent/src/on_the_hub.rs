//! The hub itself, as one of the [computers](crate::computers) that the AI works on. It is always there, so the AI can
//! work out a file with a script when everything else in the house is off, and when somebody writes on their phone.
//!
//! The data of everybody is on it. So a script there runs in a sandbox, without a question and without a way around that:
//! it reaches the folder of its conversation and has no internet. What else a computer can do, such as run commands, needs
//! one of the person's own. The work itself is done by the same code as on those, see `hub-local`, which the server brings
//! along. It has the same line to the AI as they have, only without a connection.

use std::{path::Path, sync::Arc};

use axum::body::{Body, BodyDataStream};
use futures::{StreamExt, future::BoxFuture, stream::BoxStream};
use hub_protocol::{
    Device, DeviceKind,
    ai::{
        computer::{ComputerNews, RunningCommand},
        computers::{AboutComputer, ComputerCall, ComputerEvent, ComputerReady, ComputerResult, THE_HUB, Told},
    },
};
use hub_web::ApiError;
use jiff::Timestamp;
use parking_lot::Mutex;
use sqlx::types::Json;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_stream::wrappers::UnboundedReceiverStream;
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    computers::Connected,
};

/// What people and the AI call it.
const NAME: &str = "Hub";

/// Does the work on the hub.
pub trait Workroom: Send + Sync {
    /// What the hub says about itself.
    fn about(&self) -> AboutComputer;

    /// Works for one account, for as long as this is polled. What it makes stays in a place that is only for `room`.
    fn work(&self, room: Uuid, line: HubLine) -> BoxFuture<'static, ()>;

    /// Whether anything was ever made there. After the hub is restored from a backup, nothing is.
    fn has(&self, room: Uuid) -> bool;

    /// Deletes everything that was made there, once nobody works in it any more.
    fn forget(&self, room: Uuid) -> std::io::Result<()>;
}

/// What the AI has to know when it works there.
pub const ABOUT_IT: &str = "\
You work on the hub itself, so this also goes on when every computer of the person is off. Only the tools for files and \
run_python work here. A script reaches this folder and nothing else of the hub, and has no internet. The hub installs the \
packages that you name for it. It can be a small device: read large files in parts instead of all at once.";

/// The line between the AI and the hub as a computer.
pub struct HubLine {
    account: Arc<Account>,
    events: Mutex<Option<(UnboundedReceiver<ComputerEvent>, Connected)>>,
}

type Said<T = ()> = Result<T, ApiError>;

impl HubLine {
    /// There only the first time.
    pub fn events(&self) -> BoxStream<'static, ComputerEvent> {
        let Some((events, connected)) = self.events.lock().take() else { return futures::stream::empty().boxed() };
        let events = UnboundedReceiverStream::new(events).inspect(move |_| {
            // Lasts as long as the stream.
            let _connected = &connected;
        });
        events.boxed()
    }

    pub async fn ready(&self, ready: &ComputerReady) -> Said<Vec<ComputerCall>> {
        self.account.computer_ready(THE_HUB, ready.clone(), false).await.map_err(ApiError::internal)
    }

    pub async fn result(&self, call: Uuid, result: &ComputerResult) -> Said {
        self.account.computer_result(THE_HUB, call, result.clone()).await
    }

    pub fn tell(&self, ask: Uuid, told: &Told) -> Said {
        if self.account.computer_told(THE_HUB, ask, told.clone()) { Ok(()) } else { Err(ApiError::not_found()) }
    }

    pub async fn runs(&self, command: &RunningCommand) -> Said {
        self.account.computer_command(THE_HUB, command.clone()).await
    }

    pub async fn news(&self, conversation: Uuid, news: &ComputerNews) -> Said {
        self.account.computer_news(THE_HUB, conversation, news.clone()).await
    }

    /// A file that is on its way into the folder of a conversation.
    pub async fn open(&self, parcel: Uuid) -> Said<BodyDataStream> {
        let parcel = self.account.unpack(THE_HUB, parcel).await.ok_or_else(ApiError::not_found)?;
        Ok(parcel.map_err(ApiError::from)?.into_data_stream())
    }

    /// A file that is on its way from there to the others on the hub.
    pub async fn send(&self, parcel: Uuid, file: &Path) -> Said {
        let file = tokio::fs::File::open(file).await.map_err(ApiError::internal)?;
        let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
        self.account.fill(THE_HUB, parcel, body).await.ok_or_else(ApiError::not_found)??;
        Ok(())
    }
}

impl Account {
    /// The hub among the computers, if it can be one. Without a sandbox it cannot.
    pub(crate) fn the_hub(&self) -> Option<Device> {
        self.hub.workroom.as_ref()?;
        Some(Device {
            id: THE_HUB,
            name: NAME.into(),
            platform: std::env::consts::OS.into(),
            kind: DeviceKind::Helper,
            signed_in_at: Timestamp::now(),
            last_seen_at: Timestamp::now(),
            current: false,
        })
    }

    /// Whose folders these are on the hub.
    fn room(&self) -> Uuid {
        match &self.works_for {
            WorksFor::Person { user, .. } => *user,
            WorksFor::Chat(chat) => chat.memory(),
            WorksFor::Group(group) => group.id(),
            WorksFor::Home => Uuid::nil(),
        }
    }

    /// Writes down what the hub is like, the same way as the others do when they connect. Conversations whose folder there
    /// is gone get a new one.
    pub(crate) async fn note_the_hub(&self) -> sqlx::Result<()> {
        if !self.hub.workroom.as_ref().is_some_and(|workroom| workroom.has(self.room())) {
            self.books.leave(THE_HUB).await?;
        }
        let query = match self.hub.workroom.clone() {
            Some(workroom) => sqlx::query(
                "insert into computers (device_id, about) values ($1, $2)
                 on conflict (device_id) do update set about = excluded.about",
            )
            .bind(THE_HUB)
            .bind(Json(tokio::task::spawn_blocking(move || workroom.about()).await.unwrap_or_default())),
            None => sqlx::query("delete from computers where device_id = $1").bind(THE_HUB),
        };
        query.execute(&self.books.pool).await.map(drop)
    }

    /// Whether something that was meant for the hub is still open since the last time that it ran.
    pub(crate) async fn has_work_on_the_hub(&self) -> sqlx::Result<bool> {
        let query = "select exists (select 1 from calls where state = 'waiting' and waits_for->>'device_id' = $1)";
        sqlx::query_scalar(query).bind(THE_HUB.to_string()).fetch_one(&self.books.pool).await
    }

    /// Has the hub begin to work for this account, unless it does already.
    pub(crate) fn wake_the_hub(self: &Arc<Self>) {
        let Some(workroom) = &self.hub.workroom else { return };
        let mut works = self.computers.the_hub_works.lock();
        if self.hub.is_stopping() || works.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let events = Mutex::new(Some(self.connect_computer(THE_HUB, false)));
        *works = Some(tokio::spawn(workroom.work(self.room(), HubLine { account: self.clone(), events })));
    }
}
