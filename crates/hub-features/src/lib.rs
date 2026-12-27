//! What people want that neither the app nor the assistant can do yet.
//!
//! The assistant writes it down when it cannot do something, and so does anybody in the settings. Each request is in the
//! database of those who may know of it, like everything else that is private. When the same thing comes up again, it is
//! one more reason for the request that is there, see [`note`].
//!
//! Requests stay at home. From there, a person can take one to the project on GitHub that the hub gets its versions from,
//! see [`github`]. When a new version brings what they wanted, they get a notice, see [`noticing`].

mod github;
mod news;
mod noticing;
mod routes;

use std::sync::Arc;

use futures::future::BoxFuture;
use hub_home::{Asking, ForPeople, Home, HomeError, Journal, PrivateHomes, Tables};
use hub_internet::Internet;
use hub_protocol::{
    Audience,
    features::{EditFeature, FeatureRequest, FeatureState, Features as Overview, OnGitHub, Reason},
};
use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{Connection, FromRow, PgConnection};
use tokio::sync::Notify;
use uuid::Uuid;

pub use github::Repository;
pub use routes::router;

/// What it is called in `entities`.
pub const KIND: &str = "feature_request";

static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_features_migrations",
    &[
        ("feature_requests", "id", "uuid"),
        ("feature_requests", "missing", "text"),
        ("feature_requests", "idea", "text"),
        ("feature_requests", "state", "text"),
        ("feature_requests", "answer", "text"),
        ("feature_requests", "settled_at", "timestamp with time zone"),
        ("feature_requests", "found_by_hub", "boolean"),
        ("feature_requests", "version", "text"),
        ("feature_requests", "went_to_github_at", "timestamp with time zone"),
        ("feature_requests", "issue", "bigint"),
        ("feature_request_reasons", "id", "uuid"),
        ("feature_request_reasons", "request", "uuid"),
        ("feature_request_reasons", "at", "timestamp with time zone"),
        ("feature_request_reasons", "words", "text"),
        ("feature_request_reasons", "person", "uuid"),
        ("feature_request_reasons", "conversation", "uuid"),
    ],
)
.for_people(&[ForPeople {
    table: "feature_requests",
    title: "Feature requests",
    about: "What the hub should be able to do one day",
    kind: "feature_request",
}]);

#[derive(Debug, thiserror::Error)]
pub enum FeaturesError {
    #[error("this feature request does not exist")]
    NotFound,
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = FeaturesError> = std::result::Result<T, E>;

/// What a model says in a few words. `None` without one, so whoever asks needs a way to do without.
pub type Ask = dyn Fn(Asking, &'static str, String) -> BoxFuture<'static, Option<String>> + Send + Sync;

/// Everybody with an account, those who take care of the hub first.
pub type Accounts = dyn Fn() -> BoxFuture<'static, anyhow::Result<Vec<Asking>>> + Send + Sync;

/// The names of the homes that this one is connected with.
pub type Friends = dyn Fn() -> Vec<String> + Send + Sync;

/// The version that this hub runs.
#[derive(Debug, Clone)]
pub struct Version {
    pub name: String,
    /// What has been built before this is in it.
    pub made: Option<Timestamp>,
    /// The lines of its release notes.
    pub news: Vec<String>,
}

pub struct Setup {
    pub home: Home,
    pub private: PrivateHomes,
    pub internet: Internet,
    pub journal: Journal,
    /// Where requests can go. Without it, they stay at home.
    pub repository: Option<Repository>,
    pub version: Version,
    pub accounts: Box<Accounts>,
    pub friends: Box<Friends>,
    pub ask: Box<Ask>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Features(Arc<Inner>);

struct Inner {
    setup: Setup,
    /// Somebody has gone to GitHub, so there may be something to find there soon.
    look: Notify,
}

/// Puts the tables into a database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: &Home) -> Result<()> {
    Ok(TABLES.furnish(home).await?)
}

/// Something that somebody wanted, for [`note`].
#[derive(Debug, Clone, Default)]
pub struct Wish {
    pub title: String,
    pub missing: String,
    pub idea: String,
    /// What they said, or what the assistant was doing.
    pub words: String,
    pub person: Option<(Uuid, String)>,
    pub conversation: Option<Uuid>,
}

/// A request that is there already.
#[derive(Debug, Clone, FromRow)]
pub struct Known {
    pub id: Uuid,
    pub title: String,
    pub missing: String,
    #[sqlx(try_from = "String")]
    pub state: State,
    pub answer: String,
}

/// A [`FeatureState`] as the database has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State(pub FeatureState);

impl From<String> for State {
    fn from(name: String) -> Self {
        Self(match name.as_str() {
            "coming" => FeatureState::Coming,
            "done" => FeatureState::Done,
            "declined" => FeatureState::Declined,
            _ => FeatureState::Open,
        })
    }
}

impl State {
    fn name(self) -> &'static str {
        match self.0 {
            FeatureState::Open => "open",
            FeatureState::Coming => "coming",
            FeatureState::Done => "done",
            FeatureState::Declined => "declined",
        }
    }
}

/// What came of a wish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noted {
    Added(Uuid),
    /// It was there already, and has one more reason now.
    Again {
        id: Uuid,
        times: i64,
    },
}

/// Everything that is written down there, the latest first, so that nobody writes the same twice.
pub async fn known(home: &Home) -> Result<Vec<Known>> {
    furnish(home).await?;
    let all = sqlx::query_as(
        "select f.id, e.name title, f.missing, f.state, f.answer from feature_requests f join entities e on e.id = f.id
         order by e.updated_at desc",
    );
    Ok(all.fetch_all(&mut *home.connection().await?).await?)
}

/// Writes down what somebody wanted. `same` is the request that is about the same thing, if there is one. A request with
/// the same title is, too.
pub async fn note(home: &Home, wish: Wish, same: Option<Uuid>) -> Result<Noted> {
    let edit = clean(EditFeature {
        title: wish.title.clone(),
        missing: wish.missing.clone(),
        idea: wish.idea.clone(),
        audience: Audience::Home,
    })?;
    let is_same = |known: &&Known| Some(known.id) == same || known.title.to_lowercase() == edit.title.to_lowercase();
    let there = known(home).await?.iter().find(is_same).map(|known| known.id);
    if let Some((id, name)) = &wish.person {
        // The database has to know who this is.
        home.ensure_person(*id, name).await?;
    }
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let id = there.unwrap_or_else(Uuid::now_v7);
    if there.is_none() {
        write(&mut tx, id, &edit).await?;
    }
    sqlx::query("insert into feature_request_reasons (request, words, person, conversation) values ($1, $2, $3, $4)")
        .bind(id)
        .bind(short(&wish.words, EditFeature::LONGEST_TEXT))
        .bind(wish.person.map(|(id, _)| id))
        .bind(wish.conversation)
        .execute(&mut *tx)
        .await?;
    if there.is_some() {
        // So that the latest is on top.
        sqlx::query("update entities set updated_at = now() where id = $1").bind(id).execute(&mut *tx).await?;
    }
    let times: i64 = sqlx::query_scalar("select count(*) from feature_request_reasons where request = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(if there.is_some() { Noted::Again { id, times } } else { Noted::Added(id) })
}

async fn write(connection: &mut PgConnection, id: Uuid, edit: &EditFeature) -> Result<()> {
    let is_one = sqlx::query(
        "insert into entities (id, kind, name) values ($1, $2, $3)
         on conflict (id) do update set name = excluded.name, updated_at = now() where entities.kind = $2",
    )
    .bind(id)
    .bind(KIND)
    .bind(&edit.title)
    .execute(&mut *connection)
    .await?;
    if is_one.rows_affected() == 0 {
        return Err(FeaturesError::NotFound);
    }
    sqlx::query(
        "insert into feature_requests (id, missing, idea) values ($1, $2, $3)
         on conflict (id) do update set missing = excluded.missing, idea = excluded.idea",
    )
    .bind(id)
    .bind(&edit.missing)
    .bind(&edit.idea)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    title: String,
    missing: String,
    idea: String,
    #[sqlx(try_from = "String")]
    state: State,
    answer: String,
    settled_at: Option<SqlTimestamp>,
    found_by_hub: bool,
    version: Option<String>,
    went_to_github_at: Option<SqlTimestamp>,
    issue: Option<i64>,
}

/// A request and what only the hub needs to know about it.
struct Kept {
    request: FeatureRequest,
    found_by_hub: bool,
    /// The version whose release notes were compared with it.
    version: Option<String>,
}

impl Features {
    pub fn new(setup: Setup) -> Self {
        Self(Arc::new(Inner { setup, look: Notify::new() }))
    }

    /// Every database that somebody may see, the family's last.
    async fn homes(&self, me: Asking) -> Result<Vec<(Audience, Home)>> {
        let setup = &self.0.setup;
        let all = setup.private.everywhere(&setup.home, me.user, me.person).await?;
        for (_, home) in &all {
            furnish(home).await?;
        }
        Ok(all)
    }

    /// What somebody may see, the latest first.
    pub async fn all(&self, me: Asking) -> Result<Overview> {
        let mut requests: Vec<FeatureRequest> = self.kept(me).await?.into_iter().map(|(_, one)| one.request).collect();
        requests.sort_by_key(|request| std::cmp::Reverse(request.reasons.first().map(|reason| reason.at)));
        let repository = self.0.setup.repository.as_ref().map(|repository| repository.name.clone());
        Ok(Overview { requests, repository })
    }

    async fn kept(&self, me: Asking) -> Result<Vec<(Home, Kept)>> {
        let mut all = Vec::new();
        for (audience, home) in self.homes(me).await? {
            let there = self.in_home(&home, audience).await?;
            all.extend(there.into_iter().map(|one| (home.clone(), one)));
        }
        Ok(all)
    }

    pub async fn one(&self, me: Asking, id: Uuid) -> Result<FeatureRequest> {
        Ok(self.find(me, id).await?.1.request)
    }

    async fn find(&self, me: Asking, id: Uuid) -> Result<(Home, Kept)> {
        self.kept(me).await?.into_iter().find(|(_, one)| one.request.id == id).ok_or(FeaturesError::NotFound)
    }

    async fn in_home(&self, home: &Home, audience: Audience) -> Result<Vec<Kept>> {
        let mut connection = home.connection().await?;
        let rows: Vec<Row> = sqlx::query_as(
            "select f.id, e.name title, f.missing, f.idea, f.state, f.answer, f.settled_at, f.found_by_hub, f.version,
                    f.went_to_github_at, f.issue
             from feature_requests f join entities e on e.id = f.id",
        )
        .fetch_all(&mut *connection)
        .await?;
        if rows.is_empty() {
            return Ok(vec![]);
        }
        let mut reasons: Vec<(Option<Uuid>, SqlTimestamp, String, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "select request, at, words, person, conversation from feature_request_reasons order by at desc",
        )
        .fetch_all(&mut *connection)
        .await?;
        let repository = self.0.setup.repository.as_ref();
        let kept = rows.into_iter().map(|row| {
            let of_it = reasons.extract_if(.., |(request, ..)| *request == Some(row.id));
            let reasons = of_it.map(|(_, at, words, person, conversation)| {
                let at = at.to_jiff();
                Reason { at, words, person, conversation }
            });
            let reasons = reasons.collect();
            let issue = row.issue.and_then(|number| u64::try_from(number).ok()).zip(repository);
            let on_github = match (issue, row.went_to_github_at) {
                (Some((number, repository)), _) => Some(OnGitHub::Issue { number, url: repository.issue(number) }),
                (None, Some(since)) => Some(OnGitHub::Expected { since: since.to_jiff() }),
                (None, None) => None,
            };
            let request = FeatureRequest {
                id: row.id,
                audience,
                title: row.title,
                missing: row.missing,
                idea: row.idea,
                state: row.state.0,
                answer: row.answer,
                settled_at: row.settled_at.map(|at| at.to_jiff()),
                reasons,
                on_github,
            };
            Kept { request, found_by_hub: row.found_by_hub, version: row.version }
        });
        Ok(kept.collect())
    }

    /// Adds one that a person has written.
    pub async fn add(&self, me: Asking, edit: EditFeature) -> Result<FeatureRequest> {
        let edit = clean(edit)?;
        let person = self.0.setup.home.person(me.person).await?.ok_or(FeaturesError::NotFound)?;
        let homes = self.homes(me).await?;
        let (_, home) = homes.iter().find(|(of, _)| *of == edit.audience).ok_or(FeaturesError::NotFound)?;
        let wish = Wish {
            title: edit.title,
            missing: edit.missing,
            idea: edit.idea,
            person: Some((person.id, person.name)),
            ..Wish::default()
        };
        let (Noted::Added(id) | Noted::Again { id, .. }) = note(home, wish, None).await?;
        self.one(me, id).await
    }

    pub async fn change(&self, me: Asking, id: Uuid, edit: EditFeature) -> Result<FeatureRequest> {
        let edit = clean(edit)?;
        let (home, _) = self.find(me, id).await?;
        let mut connection = home.connection().await?;
        let mut tx = connection.begin().await?;
        write(&mut tx, id, &edit).await?;
        tx.commit().await?;
        drop(connection);
        self.one(me, id).await
    }

    /// Brings back one that was deleted or changed, as it was.
    pub async fn restore(&self, me: Asking, before: FeatureRequest) -> Result<FeatureRequest> {
        let edit = clean(EditFeature {
            title: before.title,
            missing: before.missing,
            idea: before.idea,
            audience: before.audience,
        })?;
        let (id, homes) = (before.id, self.homes(me).await?);
        let (_, home) = homes.iter().find(|(of, _)| *of == edit.audience).ok_or(FeaturesError::NotFound)?;
        let people: Vec<Uuid> = self.0.setup.home.people().await?.into_iter().map(|person| person.id).collect();
        let mut connection = home.connection().await?;
        let mut tx = connection.begin().await?;
        write(&mut tx, id, &edit).await?;
        let (issue, since) = match before.on_github {
            Some(OnGitHub::Issue { number, .. }) => (i64::try_from(number).ok(), None),
            Some(OnGitHub::Expected { since }) => (None, Some(since.to_sqlx())),
            None => (None, None),
        };
        sqlx::query(
            "update feature_requests
             set state = $2, answer = $3, settled_at = $4, issue = $5, went_to_github_at = $6 where id = $1",
        )
        .bind(id)
        .bind(State(before.state).name())
        .bind(short(&before.answer, EditFeature::LONGEST_TEXT))
        .bind(before.settled_at.map(|at| at.to_sqlx()))
        .bind(issue)
        .bind(since)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from feature_request_reasons where request = $1").bind(id).execute(&mut *tx).await?;
        for reason in before.reasons {
            sqlx::query(
                "insert into feature_request_reasons (request, at, words, person, conversation)
                 select $1, $2, $3, (select id from entities where id = $4), $5",
            )
            .bind(id)
            .bind(reason.at.to_sqlx())
            .bind(short(&reason.words, EditFeature::LONGEST_TEXT))
            .bind(reason.person.filter(|person| people.contains(person)))
            .bind(reason.conversation)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        drop(connection);
        self.one(me, id).await
    }

    /// Says what has become of it, by hand.
    pub async fn settle(&self, me: Asking, id: Uuid, state: FeatureState) -> Result<FeatureRequest> {
        let (home, _) = self.find(me, id).await?;
        settle(&home, id, state, None).await?;
        self.one(me, id).await
    }

    pub async fn remove(&self, me: Asking, id: Uuid) -> Result<()> {
        let (home, _) = self.find(me, id).await?;
        let gone = sqlx::query("delete from entities where id = $1 and kind = $2")
            .bind(id)
            .bind(KIND)
            .execute(&mut *home.connection().await?)
            .await?;
        if gone.rows_affected() == 0 { Err(FeaturesError::NotFound) } else { Ok(()) }
    }

    /// Every database of this hub that has requests, with somebody who can see them. Only for work that nobody waits for.
    async fn everywhere(&self) -> anyhow::Result<Vec<(Asking, Audience, Home)>> {
        let setup = &self.0.setup;
        let accounts = (setup.accounts)().await?;
        let mut all = Vec::new();
        if let Some(first) = accounts.first() {
            furnish(&setup.home).await?;
            all.push((*first, Audience::Home, setup.home.clone()));
        }
        for one in &accounts {
            if let Some(own) = setup.private.open_if_there(one.user).await? {
                all.push((*one, Audience::Private, own.home));
            }
        }
        for circle in setup.private.circles().all() {
            let Some(member) = accounts.iter().find(|one| circle.people.contains(&one.person)) else { continue };
            if let Some(shared) = setup.private.open_if_there(circle.id).await? {
                all.push((*member, Audience::Circle(circle.id), shared.home));
            }
        }
        Ok(all)
    }

    /// Keeps up with what is built elsewhere, for as long as the hub runs.
    pub async fn work(self) {
        self.compare_with_news().await;
        self.follow_issues().await;
    }
}

/// `found` is what the hub knows about it when nobody has told it.
async fn settle(home: &Home, id: Uuid, state: FeatureState, found: Option<&str>) -> Result<()> {
    let settled_at = (state != FeatureState::Open).then(|| Timestamp::now().to_sqlx());
    sqlx::query(
        "update feature_requests set state = $2, settled_at = $3, answer = $4, found_by_hub = $5 where id = $1",
    )
    .bind(id)
    .bind(State(state).name())
    .bind(settled_at)
    .bind(found.unwrap_or_default())
    .bind(found.is_some())
    .execute(&mut *home.connection().await?)
    .await?;
    Ok(())
}

fn short(text: &str, longest: usize) -> String {
    text.trim().chars().take(longest).collect::<String>().trim_end().into()
}

fn clean(edit: EditFeature) -> Result<EditFeature> {
    let title = edit.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.trim_end_matches('.');
    let is_too_long = |text: &str| text.chars().count() > EditFeature::LONGEST_TEXT;
    if title.is_empty() {
        return Err(FeaturesError::Refused("Enter a title".into()));
    }
    if is_too_long(&edit.missing) || is_too_long(&edit.idea) {
        return Err(FeaturesError::Refused(format!("Use at most {} characters", EditFeature::LONGEST_TEXT)));
    }
    Ok(EditFeature {
        title: short(title, EditFeature::LONGEST_TITLE),
        missing: edit.missing.trim().into(),
        idea: edit.idea.trim().into(),
        ..edit
    })
}
