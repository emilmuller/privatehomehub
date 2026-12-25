//! What the files of mails look like, so that people see their photos and letters without opening another program.
//!
//! The hub has them ready when a mail comes in from a person. For everything else it gets the mail once more when somebody
//! opens it. The pictures lie with those of the pages, see [`crate::pictures`].

use hub_protocol::mail::{FileLook, FolderRole, Kind, MailFile};
use hub_reader::Look;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result,
    content::{self, Content},
    store::{MailRow, Store},
};

/// How many pixels the longer side has in a list, and in a whole window.
const SMALL: u32 = 560;
const LARGE: u32 = 2000;
/// The files of a mail are not worth getting before anybody asks if they are larger than this together, in bytes.
const MOST_BEFORE: u64 = 25 << 20;

/// A file that somebody may see.
struct Seen {
    store: Store,
    mail: MailRow,
    file: MailFile,
}

/// Whether to have the files of a new mail ready.
pub fn wants_looks(content: &Content, kind: Kind) -> bool {
    let mut files = content.files.iter().filter(|file| file.has_look()).peekable();
    kind == Kind::ForYou && files.peek().is_some() && files.map(|file| file.size).sum::<u64>() <= MOST_BEFORE
}

/// What it is called among the pictures.
fn id_of(mail: Uuid, file: u32, page: u32, side: u32) -> String {
    blake3::hash(format!("{mail}/{file}/{page}/{side}").as_bytes()).to_hex()[..32].to_owned()
}

impl Store {
    async fn look(&self, mail: Uuid, file: u32) -> Result<Option<FileLook>> {
        let pages: Option<Json<Vec<(u32, u32)>>> =
            sqlx::query_scalar("select pages from looks where mail = $1 and file = $2")
                .bind(mail)
                .bind(file as i32)
                .fetch_optional(&self.pool)
                .await?;
        Ok(pages.map(|pages| FileLook { pages: pages.0 }))
    }

    async fn keep_look(&self, mail: Uuid, file: u32, look: &FileLook) -> Result<()> {
        sqlx::query("insert into looks (mail, file, pages) values ($1, $2, $3) on conflict do nothing")
            .bind(mail)
            .bind(file as i32)
            .bind(Json(&look.pages))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// New mails with files that somebody will soon want to see. Nobody gets them a second time.
    async fn new_looks(&self) -> Result<Vec<Uuid>> {
        let query = "with fresh as (update mails set wants_looks = false where wants_looks returning id)
                     select id from fresh where not exists (
                         select from copies c join folders f on f.id = c.folder where c.mail = fresh.id and f.role = $1)";
        Ok(sqlx::query_scalar(query).bind(crate::store::word(FolderRole::Spam)).fetch_all(&self.pool).await?)
    }
}

impl Mail {
    /// The pages of a file, or the one of a photo.
    pub async fn look(&self, reader: Reader, mail: Uuid, file: u32) -> Result<FileLook> {
        let seen = self.seen(reader, mail, file).await?;
        self.look_of(reader.user, &seen).await
    }

    /// A JPEG of one page.
    pub async fn look_at(&self, reader: Reader, mail: Uuid, file: u32, page: u32, large: bool) -> Result<Vec<u8>> {
        let seen = self.seen(reader, mail, file).await?;
        let look = self.look_of(reader.user, &seen).await?;
        if page as usize >= look.pages.len() {
            return Err(MailError::NotFound);
        }
        let side = if large { LARGE } else { SMALL };
        let id = id_of(mail, file, page, side);
        let picture = match seen.store.picture(&id).await? {
            Some(picture) => picture,
            None => {
                let drawn = self.draw(reader.user, &seen, move |look| look.draw(page as usize, side)).await?.flatten();
                seen.store.keep_picture(&id, drawn.as_deref()).await?;
                drawn
            }
        };
        picture.ok_or(MailError::NotFound)
    }

    /// Nobody gets here for a mail that they cannot open.
    async fn seen(&self, reader: Reader, mail: Uuid, file: u32) -> Result<Seen> {
        let store = self.open(reader).await?;
        let mail = store.mail(mail).await?;
        let file = mail.files.iter().find(|known| known.index == file && known.has_look()).cloned();
        Ok(Seen { file: file.ok_or(MailError::NotFound)?, store, mail })
    }

    async fn look_of(&self, user: Uuid, seen: &Seen) -> Result<FileLook> {
        let (store, mail, file) = (&seen.store, seen.mail.id, seen.file.index);
        if let Some(look) = store.look(mail, file).await? {
            return Ok(look);
        }
        // Most people look at the first page, and the file is here now.
        let all =
            |look: &Look| (FileLook { pages: look.pages() }, [SMALL, LARGE].map(|side| (side, look.draw(0, side))));
        let (look, pictures) = self.draw(user, seen, all).await?.unwrap_or_default();
        for (side, picture) in pictures.iter().filter(|(side, _)| *side > 0) {
            store.keep_picture(&id_of(mail, file, 0, *side), picture.as_deref()).await?;
        }
        store.keep_look(mail, file, &look).await?;
        Ok(look)
    }

    /// Does something with what a file looks like. None if nobody can see anything in it.
    async fn draw<T: Send + 'static>(
        &self,
        user: Uuid,
        seen: &Seen,
        what: impl FnOnce(&Look) -> T + Send + 'static,
    ) -> Result<Option<T>> {
        let raw = self.whole(user, &seen.store, &seen.mail).await?;
        let (index, name) = (seen.file.index, seen.file.name.clone());
        // One photo can take a gigabyte while it is opened.
        let _turn = self.0.drawing.acquire().await;
        let drawn = tokio::task::spawn_blocking(move || {
            let (file, content) = content::file(&raw, index, &name)?;
            Look::open(&file.name, &file.mime, &content).map(|look| what(&look))
        });
        // Whatever crashes on it cannot show it either.
        Ok(drawn.await.ok().flatten())
    }

    /// Has the files of what came in ready, while nobody waits for them.
    pub(crate) async fn get_new_looks(&self, user: Uuid) -> Result<()> {
        let store = self.store(user).await?;
        for id in store.new_looks().await? {
            let mail = store.mail(id).await?;
            for file in mail.files.iter().filter(|file| file.has_look()).cloned() {
                self.look_of(user, &Seen { store: store.clone(), mail: mail.clone(), file }).await?;
            }
        }
        Ok(())
    }
}
