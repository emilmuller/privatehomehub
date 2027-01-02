//! Photos, videos, folders and albums.
//!
//! `hub-blobs` keeps the bytes. This crate remembers what they are called and decides who may see them. Everything
//! belongs to one audience: the household or a single user. Every query goes through [`Viewer`], which only knows
//! the two audiences of the person asking, so other people's private files do not exist as far as anyone can tell.

mod access;
mod albums;
mod background;
mod contacts;
mod deleted;
mod drive;
mod edits;
mod elsewhere;
mod enclosed;
mod error;
mod faces;
mod facts;
mod findable;
mod for_home;
mod heard;
mod history;
mod home_photos;
mod homes;
mod items;
mod kept;
mod lending;
mod meanings;
mod news;
mod on_calendar;
mod order;
pub mod passages;
mod places;
mod previews;
mod programs;
mod reader;
mod routes;
mod search;
mod seen;
mod sets;
mod sweep;
mod talk;
mod texts;
mod tree;
mod unsorted;
mod upkeep;
mod uploads;
mod versions;
mod wall;

use std::{panic::AssertUnwindSafe, path::PathBuf, sync::Arc, time::Duration};

use futures::FutureExt;
use hub_blobs::{Key, Store};
use hub_contacts::Contacts;
use hub_home::{Home, Journal, PrivateHomes, RestorePoints};
use hub_homes::Homes;
use hub_index::Index;
use hub_live::Live;
use hub_protocol::homes::ALBUMS;
use hub_talk::Books;
use hub_vault::Vault;
use sqlx::PgPool;
use tokio::sync::Notify;
use uuid::Uuid;

pub use access::Viewer;
pub use drive::{AREA, outside_router};
pub use elsewhere::LentPhoto;
pub use error::{FilesError, Result};
pub use heard::is_sound;
pub use homes::furnish;
pub use hub_reader::Glance;
pub use lending::{Reach, SharedAlbums, SharedFiles};
pub use order::{Diary, DiaryDay, FREELY, Form, Judge, Judging, Look, Shown, Verdict};
pub use reader::FileReader;
pub use routes::{between_homes, for_links, router};
pub use seen::{Closely, Loose, Seen, Shows};
pub use texts::{FileText, LooseText, TextPage, can_read};
pub use unsorted::{Shelf, Unsorted};

/// Everything about files. Cheap to clone.
#[derive(Clone)]
pub struct Files(Arc<Inner>);

struct Inner {
    pool: PgPool,
    /// The one this hub is in, see [`hub_protocol::Era`].
    era: Uuid,
    live: Live,
    /// Where files are found together with everything else.
    index: Index,
    vault: Vault,
    store: Store,
    /// Previews of photos from other homes, see [`kept`].
    from_others: Store,
    /// Seals the keys of all audiences. It lies with the hub's other secrets, not in the database.
    key: Key,
    home: Home,
    homes: Homes,
    /// Who else can be in a photo. Not everybody who sees the photo sees them.
    contacts: Contacts,
    /// What people say about files.
    said: Books,
    private_homes: PrivateHomes,
    journal: Journal,
    restore_points: RestorePoints,
    eyes: search::Eyes,
    ears: heard::Ears,
    new_pictures: Notify,
    new_previews: Notify,
    new_faces: Notify,
    new_texts: Notify,
    new_sounds: Notify,
    new_documents: Notify,
    /// Somebody has uploaded something without saying where it belongs.
    new_unsorted: Notify,
    /// Photos have arrived, and the model has seen them.
    new_order: Notify,
    order: order::Order,
    home_changed: Notify,
    /// Another home shares something else than before.
    shared_otherwise: Notify,
    drive: drive::Shared,
    /// Uploads that are receiving or finishing right now, because two requests must not write to one file.
    uploads: uploads::InUse,
}

/// The models that look at pictures and listen to recordings. Each is downloaded once there is something for it.
pub struct Models {
    pub folder: PathBuf,
    /// Find pictures by what they show, and people in them.
    pub search: bool,
    /// Read what is written in them.
    pub read: bool,
    /// Write down what is said in recordings and videos.
    pub hear: bool,
}

impl Files {
    #[allow(clippy::too_many_arguments)]
    pub async fn open(
        pool: PgPool,
        vault: Vault,
        store: Store,
        from_others: Store,
        key: Key,
        home: Home,
        homes: Homes,
        private_homes: PrivateHomes,
        contacts: Contacts,
        restore_points: RestorePoints,
        models: Models,
        index: Index,
        live: Live,
        journal: Journal,
        era: Uuid,
    ) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        tree::begin_era(&pool, era).await?;
        let said = Books::open(pool.clone(), homes.clone(), live.clone(), ALBUMS).await?;
        Ok(Self(Arc::new(Inner {
            pool,
            era,
            live,
            index,
            vault,
            store,
            from_others,
            key,
            contacts,
            home,
            homes,
            said,
            private_homes,
            journal,
            restore_points,
            ears: heard::Ears::new(models.hear.then(|| models.folder.clone())),
            eyes: search::Eyes::new(models),
            new_pictures: Notify::new(),
            new_previews: Notify::new(),
            new_faces: Notify::new(),
            new_texts: Notify::new(),
            new_sounds: Notify::new(),
            new_documents: Notify::new(),
            new_unsorted: Notify::new(),
            new_order: Notify::new(),
            order: Default::default(),
            home_changed: Notify::new(),
            shared_otherwise: Notify::new(),
            drive: Default::default(),
            uploads: Default::default(),
        })))
    }

    /// Everything that happens in the background, for as long as the hub runs.
    pub async fn work(self) {
        const MINUTE: Duration = Duration::from_secs(60);
        let (calm, never) = (For::Nobody(&self.0.live), Notify::new());
        let news = For::WhoeverChanges(&self.0.live);
        tokio::join!(
            async {
                let (changed, changes) = tokio::sync::mpsc::unbounded_channel();
                tokio::join!(
                    news::pass_on(&self.0.pool, &self.0.live, &changed),
                    on_calendar::pass_on(changes, &self.0.live),
                );
            },
            self.keep_findable(),
            self.hear_from_homes(),
            hub_talk::work(self.clone()),
            // Whoever adds photos waits for these.
            repeat(For::People, "Creating previews", 10 * MINUTE, &self.0.new_pictures, || async {
                // Only pictures wait for a preview, and everything new comes past here.
                self.0.new_documents.notify_one();
                self.0.new_texts.notify_one();
                self.0.new_sounds.notify_one();
                self.name_places().await?;
                self.make_previews().await?;
                self.measure_pictures().await
            }),
            repeat(calm, "Analyzing pictures", MINUTE, &self.0.new_previews, || {
                self.0.eyes.rest();
                self.look_at_pictures()
            }),
            repeat(calm, "Recognizing people", 10 * MINUTE, &self.0.new_faces, || self.recognise_people()),
            repeat(news, "Processing documents", 10 * MINUTE, &self.0.new_documents, || self.take_documents_apart()),
            repeat(news, "Reading files", 10 * MINUTE, &self.0.new_texts, || self.read_texts()),
            repeat(calm, "Transcribing recordings", 10 * MINUTE, &self.0.new_sounds, || self.listen_to_sounds()),
            repeat(news, "Organizing photos", 10 * MINUTE, &self.0.new_order, || self.keep_order()),
            repeat(news, "Backing up the databases", MINUTE, &self.0.home_changed, || self.update_homes()),
            repeat(calm, "Emptying the trash", 60 * MINUTE, &never, || self.sweep()),
            repeat(calm, "Removing previews from other homes", 60 * MINUTE, &self.0.shared_otherwise, || self
                .tidy_kept()),
        );
    }
}

/// Who waits for something that the hub does in the background. The others go first, see [`Live::let_people_go_first`].
#[derive(Clone, Copy)]
enum For<'a> {
    People,
    /// They look for what comes out of it in the next moment. Otherwise, it is only there in case it failed before.
    WhoeverChanges(&'a Live),
    Nobody(&'a Live),
}

/// Does something now, whenever there is news, and after a while in any case, in case it failed before.
async fn repeat<F>(is_for: For<'_>, what: &str, pause: Duration, news: &Notify, work: impl Fn() -> F)
where
    F: Future<Output = Result<()>> + Send,
{
    // Repeating the same complaint every minute would hide everything else.
    let mut last = None;
    let mut is_news = false;
    loop {
        match is_for {
            For::WhoeverChanges(live) if !is_news => tokio::select! {
                () = live.let_people_go_first() => {}
                () = news.notified() => {}
            },
            For::Nobody(live) => live.let_people_go_first().await,
            For::People | For::WhoeverChanges(_) => {}
        }
        // A picture that makes one of these crash must not take the others along.
        let error = match AssertUnwindSafe(async { work().await }).catch_unwind().await {
            Ok(done) => done.err().map(|error| error.to_string()),
            Err(_) => Some("it crashed".into()),
        };
        if let Some(error) = error.as_ref().filter(|_| error != last) {
            tracing::error!("{what} failed: {error}");
        }
        last = error;
        is_news = tokio::time::timeout(pause, news.notified()).await.is_ok();
    }
}
