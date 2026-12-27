//! Posts for other homes, and those of other homes.
//!
//! A home that may see something gets the list of it and compares that with its copy. So it does not matter what got lost
//! on the way, or how long somebody was away.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use hub_files::LentPhoto;
use hub_homes::HomeNews;
use hub_live::Changed;
use hub_protocol::{Extra, LONGEST_POST, List, MOST_IN_A_POST, POSTS, clean_name, known::all_known};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{Posts, Result};

/// How many are asked for at once.
pub(crate) const BATCH: usize = 25;
/// What one home can make another one remember.
const MOST_POSTS: usize = 50_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Outline {
    pub id: Uuid,
    /// Another one whenever anything about the post is another one.
    pub version: String,
}

/// A post, as other homes hear of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LentPost {
    pub id: Uuid,
    /// Somebody of the home that it comes from.
    pub author: Uuid,
    pub name: String,
    #[serde(default)]
    pub text: String,
    pub at: Timestamp,
    #[serde(default)]
    pub edited: bool,
    #[serde(default, deserialize_with = "all_known")]
    pub photos: Vec<LentPhoto>,
    #[serde(default, deserialize_with = "all_known", skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<Extra>,
}

impl LentPost {
    fn outline(&self) -> Outline {
        let all = serde_json::to_vec(self).expect("plain data");
        Outline { id: self.id, version: blake3::hash(&all).to_hex()[..16].to_owned() }
    }
}

// What this home gives

impl Posts {
    /// Those of these posts that a home may see, or all of them.
    pub(crate) async fn lent(&self, home: Uuid, only: Option<&[Uuid]>) -> Result<Vec<LentPost>> {
        let shared = self.0.homes.shared(home, POSTS).await?;
        let shared = shared.iter().filter_map(|id| id.parse().ok());
        let shared: Vec<Uuid> = shared.filter(|id| only.is_none_or(|only| only.contains(id))).collect();
        if shared.is_empty() {
            return Ok(Vec::new());
        }
        type Row = (Uuid, Uuid, String, String, SqlTimestamp, bool);
        let rows: Vec<Row> = sqlx::query_as(
            "select id, author, name, text, at, edited_at is not null from posts where id = any($1) and not is_note \
             order by at desc, id",
        )
        .bind(&shared)
        .fetch_all(&self.0.pool)
        .await?;
        let mut photos = self.0.files.lent_sets(&shared).await?;
        let posts = rows.into_iter().map(|(id, author, name, text, at, edited)| {
            let photos = photos.remove(&id).unwrap_or_default();
            LentPost { id, author, name, text, at: at.to_jiff(), edited, photos, extras: Vec::new() }
        });
        // What was left of it is gone.
        Ok(posts.filter(|post| !post.text.is_empty() || !post.photos.is_empty()).collect())
    }

    pub(crate) async fn outlines(&self, home: Uuid) -> Result<Vec<Outline>> {
        Ok(self.lent(home, None).await?.iter().map(LentPost::outline).collect())
    }

    /// Tells other homes when the photos of a post are others now, or can be shown at last. What people do to a post
    /// itself is told right away.
    pub(crate) async fn tell_homes(&self) {
        /// While photos arrive there is news all the time.
        const PAUSE: Duration = Duration::from_millis(500);
        let mut listening = self.0.live.listen_for_all();
        let mut told: HashMap<Uuid, Vec<Outline>> = HashMap::new();
        loop {
            for home in self.0.homes.connected() {
                match self.outlines(home.id).await {
                    Ok(now) => {
                        if told.get(&home.id).map_or(&[][..], Vec::as_slice) != now {
                            self.0.homes.tell(home.id, POSTS);
                            told.insert(home.id, now);
                        }
                    }
                    Err(error) => tracing::debug!(%error, "cannot tell which posts another home may see"),
                }
            }
            tokio::time::sleep(PAUSE).await;
            loop {
                match listening.next().await {
                    None => return,
                    Some(Changed::Everything) => break,
                    Some(Changed::Topics(topics)) => {
                        if topics.iter().any(|topic| [POSTS, "files", "sets"].contains(&&**topic)) {
                            break;
                        }
                    }
                }
            }
        }
    }

    // What other homes give to this one

    /// Keeps the posts of other homes up to date, for as long as the hub runs.
    pub(crate) async fn hear_from_homes(&self) {
        let homes = &self.0.homes;
        let mut news = homes.news();
        if let Err(error) = self.forget_homes().await {
            tracing::warn!(%error, "posts of homes that are gone are still here");
        }
        let mut waiting: Vec<Uuid> = homes.connected().iter().map(|home| home.id).collect();
        loop {
            for home in waiting.drain(..).filter(|home| homes.is_here(*home)) {
                let posts = self.clone();
                homes.learn(home, POSTS, move || {
                    let posts = posts.clone();
                    async move { posts.learn(home).await }
                });
            }
            match news.recv().await {
                Ok(HomeNews::Came(home)) => waiting.push(home),
                Ok(HomeNews::Changed(home, topic)) if topic == POSTS => waiting.push(home),
                Ok(HomeNews::Changed(..) | HomeNews::Shared(_) | HomeNews::Went(_)) => {}
                Ok(HomeNews::Ended(_)) => {
                    if let Err(error) = self.forget_homes().await {
                        tracing::warn!(%error, "posts of a home that is gone are still here");
                    }
                }
                Err(RecvError::Lagged(_)) => waiting = homes.connected().iter().map(|home| home.id).collect(),
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// Their photos go too, because `hub-files` hears the same.
    async fn forget_homes(&self) -> Result<()> {
        let connected: Vec<Uuid> = self.0.homes.connected().iter().map(|home| home.id).collect();
        sqlx::query("delete from posts_elsewhere where home <> all($1)").bind(connected).execute(&self.0.pool).await?;
        Ok(())
    }

    async fn learn(&self, home: Uuid) -> Result<()> {
        let mut there: Vec<Outline> = self.0.homes.list(home, "/posts", MOST_POSTS).await?;
        for outline in &mut there {
            outline.version = self.0.homes.as_read_here(&outline.version);
        }
        let ids: Vec<Uuid> = there.iter().map(|outline| outline.id).collect();
        let known: Vec<(Uuid, String)> = sqlx::query_as("select theirs, version from posts_elsewhere where home = $1")
            .bind(home)
            .fetch_all(&self.0.pool)
            .await?;
        if known.iter().any(|(id, _)| !ids.contains(id)) {
            sqlx::query("delete from posts_elsewhere where home = $1 and theirs <> all($2)")
                .bind(home)
                .bind(&ids)
                .execute(&self.0.pool)
                .await?;
            self.0.files.keep_only_sets(POSTS, home, &ids).await?;
        }
        let known: HashSet<Outline> = known.into_iter().map(|(id, version)| Outline { id, version }).collect();
        let new: Vec<&Outline> = there.iter().filter(|outline| !known.contains(outline)).collect();
        for some in new.chunks(BATCH) {
            let some: HashMap<Uuid, &str> = some.iter().map(|it| (it.id, it.version.as_str())).collect();
            let wanted: List<Uuid> = some.keys().copied().collect();
            let posts: List<LentPost> = self.0.homes.post(home, "/posts", &wanted).await?;
            for post in posts.items {
                let Some(version) = some.get(&post.id) else { continue };
                self.keep(home, version, post).await?;
            }
        }
        Ok(())
    }

    /// Nothing from another home is believed without a look at it.
    async fn keep(&self, home: Uuid, version: &str, mut post: LentPost) -> Result<()> {
        let name = clean_name(&post.name).unwrap_or_else(|_| "Someone".into());
        let text: String = post.text.chars().take(LONGEST_POST).collect();
        post.photos.truncate(MOST_IN_A_POST);
        // First, so that nobody sees the post without them.
        self.0.files.keep_set(POSTS, home, post.id, post.photos).await?;
        sqlx::query(
            "insert into posts_elsewhere (home, theirs, version, author, name, text, at, edited, extras)
             values ($1, $2, $3, $4, $5, $6, least($7, now()), $8, $9)
             on conflict (home, theirs) do update set version = excluded.version, name = excluded.name,
                 text = excluded.text, edited = excluded.edited, extras = excluded.extras",
        )
        .bind(home)
        .bind(post.id)
        .bind(version)
        .bind(post.author)
        .bind(name)
        .bind(text.trim())
        .bind(post.at.to_sqlx())
        .bind(post.edited)
        .bind(Json(Extra::checked(post.extras)))
        .execute(&self.0.pool)
        .await?;
        Ok(())
    }
}
