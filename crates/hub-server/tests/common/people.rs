//! People with an app that is open, for tests of chats.

use std::{path::Path, time::Duration};

use hub_client::{
    Chats, Session,
    messenger::{Address, Body, ChatView, Emblem, Photo, Position, Sharing, View},
    protocol::{Changed, chats::Contact},
};
use uuid::Uuid;

/// Somebody with an app that is open.
pub struct Person {
    pub session: Session,
    pub chats: Chats,
    pub address: Address,
    pub app: tokio::task::JoinHandle<()>,
}

impl Person {
    pub async fn open(session: &Session, folder: &Path) -> Self {
        let chats = Self::chats(session, folder).await;
        let address = chats.me();
        let (session, chats) = (session.clone(), chats);
        let app = tokio::spawn({
            let (session, chats) = (session.clone(), chats.clone());
            async move { session.keep_up(&chats).await }
        });
        Self { session, chats, address, app }
    }

    /// Somebody with an app that has no live connection. It looks for something new only with [`Self::looks`].
    pub async fn open_without_news(session: &Session, folder: &Path) -> Self {
        let chats = Self::chats(session, folder).await;
        let app = tokio::spawn({
            let chats = chats.clone();
            async move { chats.run().await }
        });
        Self { session: session.clone(), address: chats.me(), chats, app }
    }

    pub fn looks(&self) {
        self.chats.hear(&Changed::EVERYTHING);
    }

    /// The chats of a device that nobody is at. Every device has a folder of its own in `folder`, as they do at home.
    pub async fn chats(session: &Session, folder: &Path) -> Chats {
        let device = session.me().await.unwrap().device_id;
        session.chats(&folder.join(device.to_string())).await.unwrap()
    }

    /// Closes the app. What it remembers stays in its file.
    pub async fn close(self) -> Session {
        self.app.abort();
        let _ = self.app.await;
        self.session
    }

    pub async fn sees<T>(&self, what: &str, look: impl Fn(&View) -> Option<T>) -> T {
        let mut view = self.chats.view();
        let found = async {
            loop {
                if let Some(found) = look(&view.borrow_and_update()) {
                    return found;
                }
                view.changed().await.unwrap();
            }
        };
        match tokio::time::timeout(Duration::from_secs(20), found).await {
            Ok(found) => found,
            Err(_) => panic!("never saw {what}: {:#?}", self.chats.view().borrow().chats),
        }
    }

    pub async fn reads(&self, chat: Uuid, text: &str) {
        self.sees(text, |view| texts(view.chat(chat)?).contains(&text.to_owned()).then_some(())).await;
    }

    /// Until a photo stands for a chat, other than the ones there were `before`.
    pub async fn sees_photo(&self, chat: Uuid, before: &[&Photo]) -> Photo {
        self.sees("the photo", |view| match &view.chat(chat)?.emblem {
            Emblem::Photo(photo) if !before.contains(&photo) => Some(photo.clone()),
            _ => None,
        })
        .await
    }

    /// Until everybody else can be written to.
    pub async fn knows(&self, people: usize) {
        self.sees("the others", |view| {
            let there = |contact: &&Contact| contact.identity.is_some() && !contact.is_ai();
            (view.contacts.iter().filter(there).count() >= people).then_some(())
        })
        .await;
    }

    /// Waits until it is possible to write to these.
    pub async fn can_reach(&self, others: &[Address]) {
        self.sees("them", |view| {
            let is_there = |other: &Address| {
                view.contacts.iter().any(|contact| contact.address == *other && contact.identity.is_some())
            };
            others.iter().all(is_there).then_some(())
        })
        .await;
    }
}

impl Person {
    /// Until this person sees that somebody is there.
    pub async fn sees_at(&self, share: Uuid, latitude: f64) -> Position {
        let mut positions = self.chats.positions();
        let is_there = |all: &std::collections::HashMap<Uuid, Position>| {
            all.get(&share).is_some_and(|position| position.latitude == latitude)
        };
        let found = tokio::time::timeout(Duration::from_secs(20), positions.wait_for(is_there)).await;
        found.unwrap_or_else(|_| panic!("never saw anybody at {latitude}")).unwrap()[&share]
    }

    pub fn position(&self, share: Uuid) -> Option<Position> {
        self.chats.positions().borrow().get(&share).copied()
    }

    pub async fn sees_share(&self, chat: Uuid, share: Uuid, look: impl Fn(&Sharing) -> bool) {
        self.sees("the share", |view| shares(view.chat(chat)?).into_iter().find(|it| it.id == share && look(it))).await;
    }
}

pub fn shares(chat: &ChatView) -> Vec<Sharing> {
    let shares = chat.messages.iter().filter_map(|message| match &message.body {
        Body::Location { sharing, .. } => Some(sharing.clone()),
        _ => None,
    });
    shares.collect()
}

/// A photo in one colour, as a PNG that is wider than high.
pub fn photo(color: [u8; 3]) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(900, 700, image::Rgb(color)).write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

/// How large a picture is, and the colour in the middle of it, to the nearest hundred.
pub fn look_of(picture: &[u8]) -> ((u32, u32), [u8; 3]) {
    let picture = image::load_from_memory(picture).unwrap().to_rgb8();
    let middle = picture.get_pixel(picture.width() / 2, picture.height() / 2).0;
    (picture.dimensions(), middle.map(|part| (part + 50) / 100 * 100))
}

pub fn texts(chat: &ChatView) -> Vec<String> {
    let texts = chat.messages.iter().filter_map(|message| match &message.body {
        Body::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    texts.collect()
}
