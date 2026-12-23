//! Somebody who is in, and the line on which their hub tells what changes.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use futures::StreamExt;
use hub_client::{
    Chats, Session,
    protocol::{Changed, Me, Role},
};
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

use crate::{
    Result, Trouble, Watch,
    running::{Work, go_on, run},
};

#[derive(uniffi::Object)]
pub struct Home {
    pub(crate) session: Session,
    pub(crate) me: Me,
    pub(crate) chats: Chats,
    /// Where the phone keeps what this person saw last.
    pub(crate) folder: PathBuf,
    changes: broadcast::Sender<Changed>,
    is: watch::Sender<HubIs>,
    listening: Mutex<Option<Work>>,
    working: Mutex<Option<Work>>,
}

/// Whether the hub answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum HubIs {
    /// Nobody knows yet.
    Looking,
    There,
    /// The app keeps looking for it. What it knows is on the screen, and what people do is done when the hub is back.
    Away,
    /// The hub does not know this phone any more.
    SignedOut,
}

#[uniffi::export(with_foreign)]
pub trait HubWatcher: Send + Sync {
    fn hub_is(&self, now: HubIs);
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Myself {
    pub name: String,
    pub first_name: String,
    pub username: String,
    pub hub_name: String,
    /// The owner looks after the hub.
    pub is_owner: bool,
    pub person: String,
}

impl Home {
    pub(crate) async fn open(session: Session, me: Me, folder: &Path) -> Result<Arc<Self>> {
        let folder = folder.join(me.user_id.to_string());
        let chats = session.chats_of(&me, &folder.join("chats")).await?;
        let home = Arc::new(Self {
            session,
            me,
            chats: chats.clone(),
            folder,
            changes: broadcast::Sender::new(64),
            is: watch::Sender::new(HubIs::Looking),
            listening: Mutex::default(),
            working: Mutex::new(Some(go_on(async move { chats.run().await }))),
        });
        home.listen();
        Ok(home)
    }

    pub(crate) fn id(&self) -> String {
        format!("{}/{}", self.session.hub().key(), self.me.username)
    }

    /// Hears what changes on the hub, on a new line.
    fn listen(&self) {
        let (session, chats) = (self.session.clone(), self.chats.clone());
        let (changes, is) = (self.changes.clone(), self.is.clone());
        let work = go_on(async move {
            let mut heard = std::pin::pin!(session.changes_and_silences());
            while let Some(changed) = heard.next().await {
                let now = if changed.is_ok() { HubIs::There } else { HubIs::Away };
                is.send_if_modified(|is| std::mem::replace(is, now) != now);
                if let Ok(changed) = changed {
                    chats.hear(&changed);
                    let _ = changes.send(changed);
                }
            }
            is.send_replace(HubIs::SignedOut);
        });
        *self.listening.lock().unwrap_or_else(PoisonError::into_inner) = Some(work);
    }

    /// Lets go of the hub and of the file with the chats.
    pub(crate) fn close(&self) {
        self.listening.lock().unwrap_or_else(PoisonError::into_inner).take();
        self.working.lock().unwrap_or_else(PoisonError::into_inner).take();
    }

    pub(crate) fn changes(&self) -> Changes {
        Changes(self.changes.subscribe())
    }
}

/// What changes on the hub from now on.
pub(crate) struct Changes(broadcast::Receiver<Changed>);

impl Changes {
    /// Waits until something about `topics` has changed. One look is then enough for everything that changed until now.
    /// False when nothing will come any more.
    pub async fn about(&mut self, topics: &[&str]) -> bool {
        loop {
            match self.0.recv().await {
                Ok(changed) if !changed.concerns(topics) => {}
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    self.0 = self.0.resubscribe();
                    return true;
                }
                Err(broadcast::error::RecvError::Closed) => return false,
            }
        }
    }
}

#[uniffi::export]
impl Home {
    pub fn myself(&self) -> Myself {
        let name = self.me.person.name.clone();
        Myself {
            first_name: hub_client::messenger::words::first_name(&name).into(),
            name,
            username: self.me.username.clone(),
            hub_name: self.session.hub().info().name.clone(),
            is_owner: self.me.role == Role::Owner,
            person: self.me.person.id.to_string(),
        }
    }

    pub fn watch_hub(&self, watcher: Arc<dyn HubWatcher>) -> Arc<Watch> {
        let mut is = self.is.subscribe();
        Watch::over(async move {
            loop {
                let now = *is.borrow_and_update();
                watcher.hub_is(now);
                if is.changed().await.is_err() {
                    return;
                }
            }
        })
    }

    /// The person came back to the app, or the phone is on another network. Whatever the app was waiting for, it tries
    /// again now.
    pub fn look_again(&self) {
        if *self.is.borrow() != HubIs::SignedOut {
            self.listen();
        }
    }
}

/// Reads an id that this crate gave to the app.
pub(crate) fn id(text: &str) -> Result<Uuid> {
    text.parse().map_err(|_| Trouble::Broken)
}

/// The picture of a person changes together with `version`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Face {
    pub person: String,
    pub version: String,
}

#[uniffi::export]
impl Home {
    /// Who has a picture.
    pub async fn faces(&self) -> Result<Vec<Face>> {
        let session = self.session.clone();
        run(async move {
            let faces = session.pictures().await?;
            Ok(faces.into_iter().map(|face| Face { person: face.person.to_string(), version: face.version }).collect())
        })
        .await
    }

    /// A square JPEG.
    pub async fn face(&self, person: String) -> Result<Vec<u8>> {
        let session = self.session.clone();
        run(async move { Ok(session.picture(id(&person)?).await?) }).await
    }
}
