//! Posts: what somebody wants to tell everybody at home or a group, with photos, and the homes of friends if they choose to.
//!
//! - A post belongs to the hub on which it was written. Its author says which other homes see it, for each post anew.
//! - One for a group is for nobody else at home. [`posts!`] is the only way to read posts for somebody, and asks for the
//!   groups that they are in.
//! - Its photos stay where they are. They are a set of `hub-files`, which also hands them to other homes, without saying
//!   where they were taken.
//! - What people say about it is up to `hub-talk`, as with photos.
//! - Other homes keep a copy of the words and the list of photos, and compare it with ours whenever something changes
//!   ([`between`]).
//! - Each post of this home has a row in `entities`, so that everything can link to it.
//! - All of them can be found, also by what people say about them ([`find`]).
//! - A note on the wall at home is a post as well, but no other home ever sees it ([`wall`]). The assistant can say how
//!   long it stays there ([`stays`]).
//! - The hub hears of everything that people at home write here and of what is over ([`News`]), because the assistant can
//!   do something about it.

mod between;
mod deleted;
mod entities;
mod find;
mod for_home;
mod news;
mod routes;
mod stays;
mod talk;
mod topics;
mod wall;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::future::BoxFuture;
use hub_files::Files;
use hub_home::{Doer, Home, PrivateHomes};
use hub_homes::{Homes, HomesError, Share};
use hub_index::{Audience as Shelf, Index, Touch, gone};
use hub_live::{Live, To};
use hub_protocol::{
    Audience, ChangePost, Extra, LONGEST_POST, MOST_IN_A_POST, NewPost, Note, NoteEnd, POSTS, Post, Posts as Page,
    ProblemCode, Who, homes::Access,
};
use hub_talk::{Books, Faces, Me, Speaker, Thing, talks};
use hub_web::ApiError;
use hub_words::shortened;
use hub_written::in_words;
use jiff_sqlx::{Timestamp, ToSqlx};
use sqlx::{PgPool, types::Json};
use tokio::sync::Notify;
use uuid::Uuid;

pub use entities::furnish;
pub use routes::{between_homes, router};
pub use stays::{over_at, when_is_it_over};

/// How many posts somebody gets at once at most.
const MOST: u32 = 1000;

#[derive(Debug, thiserror::Error)]
pub enum PostsError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    NotAllowed(&'static str),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Files(#[from] hub_files::FilesError),
    #[error(transparent)]
    Homes(#[from] HomesError),
    #[error(transparent)]
    Home(#[from] hub_home::HomeError),
    #[error(transparent)]
    Talk(#[from] hub_talk::TalkError),
}

impl From<PostsError> for ApiError {
    fn from(error: PostsError) -> Self {
        match error {
            PostsError::NotFound => Self::not_found(),
            PostsError::BadRequest(why) => Self::bad_request(why),
            PostsError::NotAllowed(why) => Self::new(ProblemCode::NotAllowed, why),
            PostsError::Files(error) => error.into(),
            PostsError::Homes(error) => error.into(),
            PostsError::Home(error) => error.into(),
            PostsError::Talk(error) => error.into(),
            PostsError::Database(error) => error.into(),
        }
    }
}

/// What stops this home from learning what is new in another one.
impl From<PostsError> for HomesError {
    fn from(error: PostsError) -> Self {
        match error {
            PostsError::Homes(error) => error,
            PostsError::Files(error) => error.into(),
            other => Self::Thing(other.into()),
        }
    }
}

pub type Result<T, E = PostsError> = std::result::Result<T, E>;

/// Asks a small model about a note of this person: what it is told, and the facts. None without an AI, or when it has no
/// answer.
pub type Ask = dyn Fn(Uuid, &'static str, String) -> BoxFuture<'static, Option<String>> + Send + Sync;

/// What the assistant may want to know at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// Somebody who lives here wrote this for everybody at home, or changed the words.
    Written(Written),
    /// A note is not on the wall any more. What it said can still be true.
    Over(Uuid),
    /// Somebody has deleted a post, or it is for fewer people from now on.
    TakenBack(Uuid),
    /// The same for a comment.
    CommentTakenBack(Uuid),
}

/// A post or a comment about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub post: Wrote,
    pub is_note: bool,
    /// If this is what is new, and not the post.
    pub comment: Option<Wrote>,
    /// It was deleted, and somebody has restored it.
    pub is_back: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrote {
    pub id: Uuid,
    pub person: Uuid,
    pub name: String,
    pub text: String,
    pub at: jiff::Timestamp,
}

/// What this needs from the hub.
pub struct Setup {
    pub pool: PgPool,
    pub home: Home,
    /// Those of the groups know their posts.
    pub private_homes: PrivateHomes,
    pub homes: Homes,
    pub files: Files,
    pub index: Index,
    pub live: Live,
    /// Whether an assistant reads what people write for everyone at home, without being asked.
    pub is_read: Box<dyn Fn() -> bool + Send + Sync>,
    pub ask: Box<Ask>,
    /// Hears of every one. Nobody waits for what it does then.
    pub tell: Box<dyn Fn(News) + Send + Sync>,
}

/// Everything about posts. Cheap to clone.
#[derive(Clone)]
pub struct Posts(Arc<Inner>);

struct Inner {
    pool: PgPool,
    live: Live,
    home: Home,
    private_homes: PrivateHomes,
    homes: Homes,
    files: Files,
    said: Books,
    index: Index,
    is_read: Box<dyn Fn() -> bool + Send + Sync>,
    ask: Box<Ask>,
    tell: Box<dyn Fn(News) + Send + Sync>,
    /// Posts came, went or got other words, and `entities` has to follow.
    entities_behind: Notify,
    /// A note may have to be removed at another time than before.
    wall_changed: Notify,
    /// The assistant has a note to read.
    undecided: Notify,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    /// `None` for a post of this home.
    home: Option<Uuid>,
    theirs: Uuid,
    circle: Option<Uuid>,
    author: Uuid,
    name: String,
    text: String,
    at: Timestamp,
    edited: bool,
    arrived_at: Timestamp,
    extras: Json<Vec<Extra>>,
    is_note: bool,
    #[sqlx(flatten)]
    note: NoteRow,
}

/// What only counts for a note.
#[derive(sqlx::FromRow)]
struct NoteRow {
    color: String,
    until: Option<Timestamp>,
    chosen_by: String,
    why: String,
    removed_at: Option<Timestamp>,
    removed_by: Option<Uuid>,
    removed_name: Option<String>,
}

impl NoteRow {
    fn note(self) -> Note {
        let who = |(id, name)| Who { id, name, home: None };
        Note {
            color: self.color,
            until: self.until.map(|until| until.to_jiff()),
            chosen_by: match self.chosen_by.as_str() {
                "assistant" => NoteEnd::Assistant,
                "undecided" => NoteEnd::Undecided,
                _ => NoteEnd::Person,
            },
            why: self.why,
            removed_at: self.removed_at.map(|at| at.to_jiff()),
            removed_by: self.removed_by.zip(self.removed_name).map(who),
        }
    }
}

/// All posts, here and elsewhere, that somebody sees who is in the groups `$1`.
macro_rules! posts {
    ($rest:literal) => {
        concat!(
            "select * from (
                 select id, null::uuid as home, id as theirs, circle, author, name, text, at, edited_at is not null as edited,
                        at as arrived_at, is_note, color, until, chosen_by, why, removed_at, removed_by, removed_name,
                        coalesce(hung_at, at) as hung_at, '[]'::jsonb as extras
                 from posts where circle is null or circle = any($1)
                 union all
                 select id, home, theirs, null, author, name, text, at, edited, arrived_at,
                        false, '', null, '', '', null, null, null, at, extras from posts_elsewhere
             ) p ",
            $rest
        )
    };
}

pub(crate) use posts;

/// What a post is called where there is only room for a line.
pub(crate) fn title(text: &str) -> String {
    const LONGEST: usize = 60;
    let line = text.lines().map(in_words).find(|line| !line.is_empty()).unwrap_or_else(|| "Photos".into());
    shortened(&line, LONGEST)
}

/// Says what happened to a post or a note. What the assistant did is under its answer then.
fn touched(id: Uuid, circle: Option<Uuid>, how: Touch) {
    hub_index::touched(POSTS, id, how, Some(shelf(circle)));
}

/// Where the search has it.
fn shelf(circle: Option<Uuid>) -> Shelf {
    circle.map_or(Shelf::Home, Shelf::Own)
}

fn audience_of(circle: Option<Uuid>) -> Audience {
    circle.map_or(Audience::Home, Audience::Circle)
}

fn checked(text: &str) -> Result<String> {
    let text = text.trim();
    if text.chars().count() > LONGEST_POST {
        return Err(PostsError::BadRequest(format!("A post can have up to {LONGEST_POST} characters")));
    }
    Ok(text.into())
}

impl Posts {
    pub async fn open(setup: Setup) -> anyhow::Result<Self> {
        let Setup { pool, home, private_homes, homes, files, index, live, is_read, ask, tell } = setup;
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        let said = Books::open(pool.clone(), homes.clone(), live.clone(), POSTS).await?;
        Ok(Self(Arc::new(Inner {
            pool,
            live,
            home,
            private_homes,
            homes,
            files,
            said,
            index,
            is_read,
            ask,
            tell,
            entities_behind: Notify::new(),
            wall_changed: Notify::new(),
            undecided: Notify::new(),
        })))
    }

    /// Everything that happens in the background, for as long as the hub runs.
    pub async fn work(self) {
        tokio::join!(
            self.pass_on(),
            hub_talk::work(self.clone()),
            self.tell_homes(),
            self.hear_from_homes(),
            self.keep_entities(),
            self.keep_findable(),
            self.keep_wall(),
            self.read_notes(),
        );
    }

    /// The groups that somebody is in.
    pub(crate) fn circles_of(&self, me: &Me) -> Vec<Uuid> {
        self.0.private_homes.circles().of(me.person).into_iter().map(|circle| circle.id).collect()
    }

    /// The group that a post is for. None for everybody at home.
    fn circle(&self, me: &Me, audience: Audience) -> Result<Option<Uuid>> {
        if audience == Audience::Private {
            return Err(PostsError::BadRequest(
                "Nobody would see this post. Choose a group or everyone at home".into(),
            ));
        }
        Ok(self.0.private_homes.owner(audience, me.user, me.person)?)
    }

    /// The newest posts, as many as asked for, or those that are older than `before`.
    pub async fn newest(&self, me: &Me, count: u32, before: Option<Uuid>) -> Result<Page> {
        let count = count.clamp(1, MOST);
        let looked = self.looked(me).await?;
        let before = match before {
            Some(id) => Some((self.post(me, id).await?.at.to_sqlx(), id)),
            None => None,
        };
        let page = posts!(
            "where not is_note and ($3::timestamptz is null or (at, id) < ($3, $4)) order by at desc, id desc limit $2"
        );
        let circles = self.circles_of(me);
        let mut rows: Vec<Row> = sqlx::query_as(page)
            .bind(&circles)
            .bind(i64::from(count) + 1)
            .bind(before.map(|(at, _)| at))
            .bind(before.map(|(_, id)| id))
            .fetch_all(&self.0.pool)
            .await?;
        let more = rows.len() > count as usize;
        rows.truncate(count as usize);
        let unseen: i64 = sqlx::query_scalar(
            "select (select count(*) from posts where at > $1 and author <> $2 and removed_at is null
                         and (circle is null or circle = any($3)))
                  + (select count(*) from posts_elsewhere where arrived_at > $1)",
        )
        .bind(looked)
        .bind(me.person)
        .bind(&circles)
        .fetch_one(&self.0.pool)
        .await?;
        Ok(Page { posts: self.show(me, rows, looked).await?, more, unseen: unseen as u32 })
    }

    pub async fn post(&self, me: &Me, id: Uuid) -> Result<Post> {
        let looked = self.looked(me).await?;
        let row: Option<Row> = sqlx::query_as(posts!("where id = $2"))
            .bind(self.circles_of(me))
            .bind(id)
            .fetch_optional(&self.0.pool)
            .await?;
        let posts = self.show(me, row.into_iter().collect(), looked).await?;
        posts.into_iter().next().ok_or(PostsError::NotFound)
    }

    /// When somebody last looked. Whoever comes for the first time has missed nothing.
    async fn looked(&self, me: &Me) -> Result<Timestamp> {
        let looked = "select at from looked where person = $1";
        if let Some(at) = sqlx::query_scalar(looked).bind(me.person).fetch_optional(&self.0.pool).await? {
            return Ok(at);
        }
        sqlx::query("insert into looked (person) values ($1) on conflict do nothing")
            .bind(me.person)
            .execute(&self.0.pool)
            .await?;
        Ok(sqlx::query_scalar(looked).bind(me.person).fetch_one(&self.0.pool).await?)
    }

    /// Somebody has seen everything there is.
    pub async fn look(&self, me: &Me) -> Result<()> {
        sqlx::query("insert into looked (person) values ($1) on conflict (person) do update set at = now()")
            .bind(me.person)
            .execute(&self.0.pool)
            .await?;
        self.0.live.tell(To::User(me.user), POSTS);
        Ok(())
    }

    async fn show(&self, me: &Me, rows: Vec<Row>, looked: Timestamp) -> Result<Vec<Post>> {
        let here: Vec<Uuid> = rows.iter().filter(|row| row.home.is_none()).map(|row| row.id).collect();
        let away: Vec<(Uuid, Uuid)> = rows.iter().filter_map(|row| Some((row.home?, row.theirs))).collect();
        let things: Vec<(Uuid, Thing)> = rows
            .iter()
            .map(|row| {
                let thing = match row.home {
                    Some(home) => Thing::There { home, theirs: row.theirs },
                    None => Thing::Here { is_mine: row.author == me.person },
                };
                (row.id, thing)
            })
            .collect();
        let mut photos = self.0.files.sets(&here).await?;
        let mut photos_away = self.0.files.sets_elsewhere(POSTS, &away).await?;
        let mut said = talks(self, me, &things).await?;
        let mut shared = self.0.homes.who_sees(POSTS).await?;
        let faces = Faces::known_to(&self.0.homes).await?;
        let keys: HashMap<Uuid, _> = self.0.homes.connected().into_iter().map(|home| (home.id, home.key)).collect();

        let posts = rows.into_iter().filter_map(|row| {
            let Row { id, home, theirs, circle, author, name, text, at, edited, arrived_at, is_note, note, extras } =
                row;
            let Json(extras) = extras;
            let (photos, author, is_mine) = match home {
                None => {
                    let who = Who { id: author, name, home: None };
                    (photos.remove(&id).unwrap_or_default(), who, author == me.person)
                }
                Some(home) => {
                    let speaker = Speaker { home: *keys.get(&home)?, home_name: None, person: author, name };
                    (photos_away.remove(&(home, theirs)).unwrap_or_default(), faces.who(speaker), false)
                }
            };
            // All it had were photos that somebody has deleted.
            if text.is_empty() && photos.is_empty() && extras.is_empty() {
                return None;
            }
            Some(Post {
                id,
                author,
                text,
                photos,
                extras,
                at: at.to_jiff(),
                edited,
                audience: audience_of(circle),
                homes: shared.remove(&id.to_string()).unwrap_or_default(),
                is_mine,
                is_new: !is_mine && arrived_at.to_jiff() > looked.to_jiff(),
                talk: said.remove(&id).unwrap_or_default(),
                note: is_note.then(|| note.note()),
            })
        });
        Ok(posts.collect())
    }

    /// Who wrote it, for somebody who sees it, also if nothing is left in it. None if they don't, and for one of another home.
    pub(crate) async fn author_for(&self, me: &Me, post: Uuid) -> sqlx::Result<Option<Uuid>> {
        sqlx::query_scalar("select author from posts where id = $1 and (circle is null or circle = any($2))")
            .bind(post)
            .bind(self.circles_of(me))
            .fetch_optional(&self.0.pool)
            .await
    }

    /// Also of one that whoever asks does not see.
    async fn author(&self, post: Uuid) -> Result<Uuid> {
        let author = sqlx::query_scalar("select author from posts where id = $1").bind(post);
        author.fetch_optional(&self.0.pool).await?.ok_or(PostsError::NotFound)
    }

    fn checked_photos(photos: &[Uuid]) -> Result<()> {
        if photos.len() > MOST_IN_A_POST {
            return Err(PostsError::BadRequest(format!("A post can have up to {MOST_IN_A_POST} photos and videos")));
        }
        Ok(())
    }

    fn checked_homes(&self, homes: &[Uuid]) -> Result<()> {
        let connected: HashSet<Uuid> = self.0.homes.connected().iter().map(|home| home.id).collect();
        if homes.iter().all(|home| connected.contains(home)) { Ok(()) } else { Err(PostsError::NotFound) }
    }

    /// Writes a post. Those that it is for see it, and the homes in it.
    pub async fn write(&self, me: &Me, new: NewPost) -> Result<Post> {
        let id = new.id.unwrap_or_else(Uuid::now_v7);
        match self.author(id).await {
            // The answer got lost the last time.
            Ok(author) if author == me.person => return self.post(me, id).await,
            Ok(_) => return Err(PostsError::BadRequest("This post already exists".into())),
            Err(PostsError::NotFound) => {}
            Err(error) => return Err(error),
        }
        let text = checked(&new.text)?;
        Self::checked_photos(&new.photos)?;
        if text.is_empty() && new.photos.is_empty() {
            return Err(PostsError::BadRequest("This post is empty".into()));
        }
        self.checked_homes(&new.homes)?;
        self.may_share(me, id, &text, &new.homes).await?;
        let circle = self.circle(me, new.audience)?;
        let person = self.0.home.person(me.person).await?.ok_or(PostsError::NotFound)?;
        if !new.photos.is_empty() {
            let viewer = self.0.files.viewer(me.user, me.person, me.is_owner).await?;
            self.0.files.put_together(&viewer, POSTS, id, new.audience, &new.photos).await?;
        }
        let new_post =
            "insert into posts (id, author, name, text, at, circle) values ($1, $2, $3, $4, least($5, now()), $6)";
        sqlx::query(new_post)
            .bind(id)
            .bind(person.id)
            .bind(person.name)
            .bind(&text)
            .bind(new.at.map(|at| at.to_sqlx()))
            .bind(circle)
            .execute(&self.0.pool)
            .await?;
        self.share_with(me, id, &text, new.audience, &new.homes).await?;
        self.0.entities_behind.notify_one();
        touched(id, circle, Touch::Added);
        let post = self.post(me, id).await?;
        self.tell_of(&post);
        Ok(post)
    }

    /// Lets the hub know what somebody at home has written. What the assistant writes for them is no news to it. It hears
    /// this for everybody at home, so what is for a group stays there.
    fn tell_of(&self, post: &Post) {
        self.tell_what(post, None, false);
    }

    /// The same for a comment about it, or for something that somebody has restored.
    pub(crate) fn tell_what(&self, post: &Post, comment: Option<Wrote>, is_back: bool) {
        if post.audience == Audience::Home && !Doer::now().is_some_and(|doer| doer.is_assistant) {
            let is_note = post.note.is_some();
            let Post { id, author: Who { id: person, name, .. }, text, at, .. } = post.clone();
            let post = Wrote { id, person, name, text, at };
            (self.0.tell)(News::Written(Written { post, is_note, comment, is_back }));
        }
    }

    /// Only whoever wrote it can do that.
    pub async fn change(&self, me: &Me, id: Uuid, change: ChangePost) -> Result<Post> {
        let ChangePost { text, audience, photos, homes } = change;
        let before = self.post(me, id).await?;
        if !before.is_mine {
            return Err(PostsError::NotAllowed("Only the author of a post can edit it"));
        }
        if before.note.is_some() && homes.as_ref().is_some_and(|homes| !homes.is_empty()) {
            return Err(PostsError::NotAllowed("Only people at home can see a note"));
        }
        let audience = audience.unwrap_or(before.audience);
        if before.note.is_some() && audience != Audience::Home {
            return Err(PostsError::NotAllowed("Everyone at home can see a note on the wall"));
        }
        let circle = self.circle(me, audience)?;
        let moves = audience != before.audience;
        let text = text.as_deref().map(checked).transpose()?.unwrap_or_else(|| before.text.clone());
        let had: Vec<Uuid> = before.photos.iter().map(|photo| photo.id).collect();
        let photos = photos.unwrap_or_else(|| had.clone());
        Self::checked_photos(&photos)?;
        if text.is_empty() && photos.is_empty() {
            return Err(PostsError::BadRequest("This post would be empty. Delete it instead".into()));
        }
        // Homes that do not see it any more must not get the new words, and new ones must not get the old words.
        if let Some(homes) = &homes {
            self.checked_homes(homes)?;
            let new: Vec<Uuid> = homes.iter().copied().filter(|home| !before.homes.contains(home)).collect();
            self.may_share(me, id, &text, &new).await?;
            for home in before.homes.iter().filter(|home| !homes.contains(home)) {
                self.0.homes.stop_sharing(*home, POSTS, &id.to_string()).await?;
            }
        }
        if photos != had || moves && !photos.is_empty() {
            let viewer = self.0.files.viewer(me.user, me.person, me.is_owner).await?;
            self.0.files.put_together(&viewer, POSTS, id, audience, &photos).await?;
        }
        if moves {
            sqlx::query("update posts set circle = $2 where id = $1")
                .bind(id)
                .bind(circle)
                .execute(&self.0.pool)
                .await?;
            // Whoever does not see it any more must not find it either, and the assistant forgets what it read.
            let was = self.circle(me, before.audience)?;
            gone(POSTS, id, ("post", &title(&before.text)), Some(shelf(was)));
            (self.0.tell)(News::TakenBack(id));
            for home in homes.as_ref().unwrap_or(&before.homes) {
                self.share_as(me.user, id, &title(&text), audience, *home).await?;
            }
            self.0.entities_behind.notify_one();
        }
        if text != before.text || photos != had {
            sqlx::query("update posts set text = $2, edited_at = now() where id = $1")
                .bind(id)
                .bind(&text)
                .execute(&self.0.pool)
                .await?;
            self.0.homes.rename_share(POSTS, &id.to_string(), &title(&text)).await?;
            self.0.entities_behind.notify_one();
            for home in self.0.homes.who_sees(POSTS).await?.remove(&id.to_string()).unwrap_or_default() {
                self.0.homes.tell(home, POSTS);
            }
        }
        if let Some(homes) = homes {
            self.share_with(me, id, &text, audience, &homes).await?;
            self.0.live.tell(To::Everyone, POSTS);
        }
        touched(id, circle, if moves { Touch::Added } else { Touch::Changed });
        let post = self.post(me, id).await?;
        if post.text != before.text || moves {
            self.tell_of(&post);
        }
        if moves {
            self.tell_of_comments(&post).await?;
        }
        Ok(post)
    }

    async fn share_with(&self, me: &Me, id: Uuid, text: &str, audience: Audience, homes: &[Uuid]) -> Result<()> {
        for home in homes {
            self.share_as(me.user, id, &title(text), audience, *home).await?;
        }
        Ok(())
    }

    /// Before anything about the post is different. A child is told which homes need permission once they all were asked for.
    async fn may_share(&self, me: &Me, id: Uuid, text: &str, homes: &[Uuid]) -> Result<()> {
        let mut answer = Ok(());
        for home in homes {
            answer = answer.and(self.0.homes.may_share(*home, me.user, POSTS, &id.to_string(), &title(text)).await);
        }
        Ok(answer?)
    }

    /// `audience` are those at home who see it.
    async fn share_as(&self, by: Uuid, id: Uuid, label: &str, audience: Audience, home: Uuid) -> Result<()> {
        let (item, access) = (&id.to_string(), Access::Read);
        self.0.homes.share(home, Share { area: POSTS, item, label, by, audience, access, shows: &[] }).await?;
        Ok(())
    }

    /// Deletes it for good.
    async fn erase(&self, id: Uuid) -> Result<()> {
        self.0.homes.stop_sharing_everywhere(POSTS, &id.to_string()).await?;
        let was: Option<(String, bool, Option<Uuid>)> =
            sqlx::query_as("delete from posts where id = $1 returning text, is_note, circle")
                .bind(id)
                .fetch_optional(&self.0.pool)
                .await?;
        if let Some((text, is_note, circle)) = was {
            (self.0.tell)(News::Over(id));
            gone(POSTS, id, (if is_note { "note" } else { "post" }, &title(&text)), Some(shelf(circle)));
        }
        self.0.files.take_apart(id).await?;
        self.0.entities_behind.notify_one();
        Ok(())
    }

    /// Deletes all posts of a group for good, because it is gone.
    pub async fn forget_group(&self, circle: Uuid) -> Result<()> {
        let posts: Vec<Uuid> =
            sqlx::query_scalar("select id from posts where circle = $1").bind(circle).fetch_all(&self.0.pool).await?;
        for post in posts {
            self.erase(post).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(title("\n  First snow!  \nEverybody was out."), "First snow!");
        assert_eq!(title("So this is *the plan*\n- skiing"), "So this is the plan");
        assert_eq!(title(""), "Photos");
        let long = "We walked all the way around the lake, and then the dog, of course, jumped in";
        assert_eq!(title(long), "We walked all the way around the lake, and then the dog, of…");
    }
}
