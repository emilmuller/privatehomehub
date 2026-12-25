//! The photos that stand for groups. They are kept among the faces of people, by the id of their chat, so whatever can
//! show a person can show a group as well.

use std::{collections::HashMap, time::Duration};

use bytes::Bytes;
use gpui_kit::{Context, SharedString};
use hub_app::{Account, failure, online};
use hub_client::{
    Error,
    messenger::{Emblem, Wish},
};
use hub_ui::{Face, Faces};
use uuid::Uuid;

use crate::chats::Chats;

/// How long to wait before another try when the hub cannot be reached.
const PAUSE: Duration = Duration::from_secs(4);

#[derive(Default)]
pub struct GroupPhotos {
    /// Which photo each chat shows, or which is on its way here.
    shown: HashMap<Uuid, Uuid>,
    /// Chats with a photo that somebody chose here and that is on its way to the others, with a number for each choice.
    /// This device shows it already.
    leaving: HashMap<Uuid, u64>,
    choices: u64,
    /// Why the photo of a chat did not get to the others.
    troubles: HashMap<Uuid, SharedString>,
}

impl Chats {
    /// Shows the photos that the groups have now.
    pub(crate) fn show_group_photos(&mut self, cx: &mut Context<Self>) {
        for chat in self.view().chats.clone() {
            let Emblem::Photo(photo) = &chat.emblem else {
                self.photos.shown.remove(&chat.id);
                if Faces::knows(chat.id, cx) && !self.photos.leaving.contains_key(&chat.id) {
                    Faces::set(chat.id, None, cx);
                }
                continue;
            };
            let (chat, photo) = (chat.id, photo.clone());
            if self.photos.leaving.contains_key(&chat) || self.photos.shown.insert(chat, photo.id) == Some(photo.id) {
                continue;
            }
            let (session, id) = (Account::session(cx), photo.id);
            let answer = online(cx, async move {
                let jpeg = session.photo_of_chat(chat, &photo).await?;
                let face = tokio::task::spawn_blocking(move || Face::new(&jpeg)).await;
                face.expect("reading a picture does not panic").map_err(|_| Error::Protocol)
            });
            cx.spawn(async move |this, cx| {
                let face = match answer.await {
                    Ok(face) => Some(face),
                    // Not a picture.
                    Err(Error::Protocol) => None,
                    Err(error) => {
                        tracing::debug!(%error, "the photo of a group is not here yet");
                        cx.background_executor().timer(PAUSE * 5).await;
                        return this.update(cx, |this, cx| {
                            if this.photos.shown.get(&chat) == Some(&id) {
                                this.photos.shown.remove(&chat);
                                this.show_group_photos(cx);
                            }
                        });
                    }
                };
                this.update(cx, |this, cx| {
                    // There may be yet another one in the meantime.
                    if this.photos.shown.get(&chat) == Some(&id) && !this.photos.leaving.contains_key(&chat) {
                        Faces::set(chat, face, cx);
                    }
                })
            })
            .detach();
        }
    }

    /// Has a photo stand for a group. This device shows it at once, and it waits here for as long as the hub cannot be
    /// reached, just as messages do.
    pub fn show_photo(&mut self, chat: Uuid, jpeg: Bytes, face: Face, cx: &mut Context<Self>) {
        let Some(client) = self.client() else { return };
        self.photos.choices += 1;
        let choice = self.photos.choices;
        self.photos.leaving.insert(chat, choice);
        self.photos.troubles.remove(&chat);
        Faces::set(chat, Some(face), cx);
        let session = Account::session(cx);
        cx.spawn(async move |this, cx| {
            let send = |this: &mut Self, cx: &mut Context<Self>| {
                let (session, client, jpeg) = (session.clone(), client.clone(), jpeg.clone());
                let is_wanted = this.photos.leaving.get(&chat) == Some(&choice);
                is_wanted.then(|| online(cx, async move { session.show_photo(&client, chat, jpeg).await }))
            };
            while let Ok(Some(sending)) = this.update(cx, send) {
                let answer = sending.await;
                if let Err(Error::Unreachable) = answer {
                    cx.background_executor().timer(PAUSE).await;
                    continue;
                }
                let _ = this.update(cx, |this, cx| this.photo_sent(chat, choice, answer, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// The hub has the photo that somebody chose here, or does not want it.
    fn photo_sent(&mut self, chat: Uuid, choice: u64, answer: Result<Uuid, Error>, cx: &mut Context<Self>) {
        // Somebody may have chosen something else in the meantime.
        if self.photos.leaving.get(&chat) != Some(&choice) {
            return;
        }
        self.photos.leaving.remove(&chat);
        match answer {
            // It is the one that this device shows already.
            Ok(photo) => drop(self.photos.shown.insert(chat, photo)),
            Err(error) => {
                let words = format!("The group picture couldn't be uploaded. {}", failure(&error, cx));
                self.photos.troubles.insert(chat, words.into());
                self.photos.shown.remove(&chat);
            }
        }
        self.show_group_photos(cx);
        cx.notify();
    }

    /// Has an emoji stand for a group, or nothing but those in it.
    pub fn show_emblem(&mut self, chat: Uuid, emblem: Emblem, cx: &mut Context<Self>) {
        self.photos.leaving.remove(&chat);
        self.photos.troubles.remove(&chat);
        self.change(chat, Wish::Show(emblem));
        self.show_group_photos(cx);
        cx.notify();
    }

    pub fn photo_trouble(&self, chat: Uuid) -> Option<SharedString> {
        self.photos.troubles.get(&chat).cloned()
    }

    pub fn forget_photo_trouble(&mut self, chat: Uuid, cx: &mut Context<Self>) {
        self.photos.troubles.remove(&chat);
        cx.notify();
    }
}
