//! What people work on for longer, such as a trip, a move or a website, with everything that belongs to it.
//!
//! A project is an entity like a person or an event. One that everybody at home has is in the home database, and one that
//! only one person has is in their private database, so PostgreSQL keeps them apart and not a rule in here. What belongs
//! to a project can be any other entity.
//!
//! **Privacy.** In a project of the family, somebody can have things that only they see. That these belong to it stands in
//! their own private database, so nobody else even hears that there is something.
//!
//! Which conversations belong to a project, and in which folder of a computer the AI works for it, is not in here: that
//! belongs to one person and is kept where the AI cannot change it, in the books of `hub-agent`.

use hub_home::{Home, HomeConnection, HomeError, Part};
use hub_protocol::projects::ProjectThing;
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{AssertSqlSafe, Connection, PgConnection, migrate::Migrator};
use uuid::Uuid;

/// What the kind of a project is called in `entities`.
pub const KIND: &str = "project";

const NEEDED: &[Part] = &[
    ("projects", "id", "uuid"),
    ("projects", "icon", "text"),
    ("projects", "about", "text"),
    ("projects", "made_by", "uuid"),
    ("project_things", "project", "uuid"),
    ("project_things", "thing", "uuid"),
    ("project_things", "added_at", "timestamp with time zone"),
];

static TABLES: Migrator = sqlx::migrate!();
/// Which of them a database has had.
const DONE: &str = "_project_migrations";

type Result<T> = std::result::Result<T, HomeError>;

/// A project, as far as everybody who has it sees the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub icon: String,
    pub about: String,
    /// The person who made it.
    pub made_by: Option<Uuid>,
    /// Only one person has it.
    pub private: bool,
    pub created_at: Timestamp,
}

type Row = (Uuid, String, String, String, Option<Uuid>, SqlTimestamp);

const ROWS: &str = "select id, name, icon, about, made_by, e.created_at from projects join entities e using (id)";

/// Puts the tables into a database.
pub async fn furnish(home: Home) -> Result<()> {
    get_ready(&home).await
}

/// Cheap after the first time, so it is done for everybody who asks: going back to an old restore point can take the
/// tables away while the hub runs.
async fn get_ready(home: &Home) -> Result<()> {
    /// Only one at a time, so that nobody sees half of it.
    static PREPARING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    home.needs(NEEDED);
    if !is_ready(home).await? {
        let _one = PREPARING.lock().await;
        if !is_ready(home).await? {
            home.update(sqlx::migrate!(), DONE).await?;
        }
    }
    Ok(())
}

async fn is_ready(home: &Home) -> Result<bool> {
    let mut connection = home.connection().await?;
    let there: bool =
        sqlx::query_scalar("select to_regclass($1) is not null").bind(DONE).fetch_one(&mut *connection).await?;
    if !there {
        return Ok(false);
    }
    let newest = format!("select max(version) from {DONE} where success");
    let newest: Option<i64> = sqlx::query_scalar(AssertSqlSafe(newest)).fetch_one(&mut *connection).await?;
    Ok(newest >= TABLES.iter().map(|migration| migration.version).max())
}

/// The projects of one person: those of the family and their own.
pub struct Projects {
    home: Home,
    private: Home,
}

impl Projects {
    pub async fn open(home: &Home, private: &Home) -> Result<Self> {
        get_ready(home).await?;
        get_ready(private).await?;
        Ok(Self { home: home.clone(), private: private.clone() })
    }

    fn place(&self, private: bool) -> &Home {
        if private { &self.private } else { &self.home }
    }

    async fn connection(&self, private: bool) -> Result<HomeConnection> {
        self.place(private).connection().await
    }

    /// Those that were made last come first.
    pub async fn all(&self) -> Result<Vec<Project>> {
        let mut all = vec![];
        for private in [false, true] {
            let rows: Vec<Row> = sqlx::query_as(ROWS).fetch_all(&mut *self.connection(private).await?).await?;
            all.extend(rows.into_iter().map(|row| project(row, private)));
        }
        all.sort_by_key(|project| std::cmp::Reverse(project.created_at));
        Ok(all)
    }

    pub async fn one(&self, id: Uuid) -> Result<Option<Project>> {
        for private in [true, false] {
            let mut connection = self.connection(private).await?;
            let row: Option<Row> = sqlx::query_as(AssertSqlSafe(format!("{ROWS} where id = $1")))
                .bind(id)
                .fetch_optional(&mut *connection)
                .await?;
            if let Some(row) = row {
                return Ok(Some(project(row, private)));
            }
        }
        Ok(None)
    }

    pub async fn make(&self, name: &str, icon: &str, about: &str, made_by: Uuid, private: bool) -> Result<Project> {
        let (id, created_at) = (Uuid::now_v7(), Timestamp::now());
        let project = Project {
            id,
            name: name.into(),
            icon: icon.into(),
            about: about.into(),
            made_by: Some(made_by),
            private,
            created_at,
        };
        self.save(&project).await?;
        Ok(project)
    }

    /// Writes down a project the way it is now. If somebody else has it from now on, it moves to the other database.
    pub async fn save(&self, project: &Project) -> Result<()> {
        let mut connection = self.connection(project.private).await?;
        let mut tx = connection.begin().await?;
        sqlx::query(
            "insert into entities (id, kind, name, created_at) values ($1, $2, $3, $4)
             on conflict (id) do update set name = excluded.name, updated_at = now()",
        )
        .bind(project.id)
        .bind(KIND)
        .bind(&project.name)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(project.created_at))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "insert into projects (id, icon, about, made_by) values ($1, $2, $3, $4) on conflict (id) do update set
                 icon = excluded.icon, about = excluded.about, made_by = excluded.made_by",
        )
        .bind(project.id)
        .bind(&project.icon)
        .bind(&project.about)
        .bind(project.made_by)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        drop(connection);
        // It is there twice for a moment, which is better than nowhere.
        self.move_things(project).await?;
        self.forget(project.id, !project.private).await
    }

    /// What everybody at home can see belongs to a project of the family for everybody. The rest stays with this person.
    async fn move_things(&self, project: &Project) -> Result<()> {
        let known = things_of(&mut *self.connection(!project.private).await?, project.id).await?;
        if known.is_empty() {
            return Ok(());
        }
        let theirs = match project.private {
            true => known,
            false => {
                known_as(&mut *self.connection(false).await?, &known).await?.into_iter().map(|row| row.0).collect()
            }
        };
        add_to(&mut *self.connection(project.private).await?, project.id, &theirs).await?;
        let query = sqlx::query("delete from project_things where project = $1 and thing = any($2)");
        query.bind(project.id).bind(&theirs).execute(&mut *self.connection(!project.private).await?).await?;
        Ok(())
    }

    /// Whatever belonged to it stays where it is.
    pub async fn remove(&self, project: &Project) -> Result<()> {
        self.forget(project.id, project.private).await?;
        for private in [false, true] {
            sqlx::query("delete from project_things where project = $1")
                .bind(project.id)
                .execute(&mut *self.connection(private).await?)
                .await?;
        }
        Ok(())
    }

    async fn forget(&self, id: Uuid, private: bool) -> Result<()> {
        let query = sqlx::query("delete from entities where id = $1 and kind = $2").bind(id).bind(KIND);
        query.execute(&mut *self.connection(private).await?).await?;
        Ok(())
    }

    // What belongs to it

    /// What this person knows to belong to it, the newest last.
    pub async fn things(&self, project: Uuid) -> Result<Vec<ProjectThing>> {
        let mut ids = things_of(&mut *self.connection(false).await?, project).await?;
        for own in things_of(&mut *self.connection(true).await?, project).await? {
            if !ids.contains(&own) {
                ids.push(own);
            }
        }
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut things = vec![];
        for private in [false, true] {
            let known = known_as(&mut *self.connection(private).await?, &ids).await?;
            things.extend(known.into_iter().map(|(id, kind, name)| ProjectThing { id, kind, name, private }));
        }
        // Whatever is gone by now is in neither of them.
        things.sort_by_key(|thing| ids.iter().position(|id| *id == thing.id));
        things.dedup_by_key(|thing| thing.id);
        Ok(things)
    }

    /// Returns those that are nowhere to be found.
    pub async fn add(&self, project: &Project, things: &[Uuid]) -> Result<Vec<Uuid>> {
        let ids = |rows: Vec<Known>| rows.into_iter().map(|row| row.0).collect::<Vec<_>>();
        let of_the_home = ids(known_as(&mut *self.connection(false).await?, things).await?);
        let own = ids(known_as(&mut *self.connection(true).await?, things).await?);
        let own = own.into_iter().filter(|id| !of_the_home.contains(id)).collect::<Vec<_>>();
        add_to(&mut *self.connection(project.private).await?, project.id, &of_the_home).await?;
        add_to(&mut *self.connection(true).await?, project.id, &own).await?;
        Ok(things.iter().copied().filter(|id| !of_the_home.contains(id) && !own.contains(id)).collect())
    }

    /// The thing itself stays.
    pub async fn take_out(&self, project: Uuid, thing: Uuid) -> Result<()> {
        for private in [false, true] {
            let query = sqlx::query("delete from project_things where project = $1 and thing = $2");
            query.bind(project).bind(thing).execute(&mut *self.connection(private).await?).await?;
        }
        Ok(())
    }
}

fn project((id, name, icon, about, made_by, created_at): Row, private: bool) -> Project {
    Project { id, name, icon, about, made_by, private, created_at: created_at.to_jiff() }
}

/// The id, the kind and the name of an entity.
type Known = (Uuid, String, String);

async fn known_as(connection: &mut PgConnection, ids: &[Uuid]) -> Result<Vec<Known>> {
    let query = "select id, kind, name from entities where id = any($1)";
    Ok(sqlx::query_as(query).bind(ids).fetch_all(connection).await?)
}

async fn things_of(connection: &mut PgConnection, project: Uuid) -> Result<Vec<Uuid>> {
    let query = "select thing from project_things where project = $1 order by added_at, thing";
    Ok(sqlx::query_scalar(query).bind(project).fetch_all(connection).await?)
}

async fn add_to(connection: &mut PgConnection, project: Uuid, things: &[Uuid]) -> Result<()> {
    if !things.is_empty() {
        let query = "insert into project_things (project, thing) select $1, unnest($2::uuid[]) on conflict do nothing";
        sqlx::query(query).bind(project).bind(things).execute(connection).await?;
    }
    Ok(())
}
