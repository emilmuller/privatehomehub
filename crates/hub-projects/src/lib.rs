//! What people work on for longer, such as a trip, a move or a website, with everything that belongs to it.
//!
//! A project is an entity like a person or an event. It is in the database of whoever has it: everybody at home, one
//! person, or a group. So PostgreSQL keeps them apart and not a rule in here. What belongs to a project can be any other
//! entity.
//!
//! **Privacy.** In a project that several people have, somebody can have things that not all of them see. That these belong
//! to it stands in the database of those who do, so the others do not even hear that there is something.
//!
//! Which conversations belong to a project, and in which folder of a computer the AI works for it, is not in here: that
//! belongs to one person and is kept where the AI cannot change it, in the books of `hub-agent`.

use hub_home::{Home, HomeConnection, HomeError, Tables};
use hub_protocol::{Audience, projects::ProjectThing};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use uuid::Uuid;

/// What the kind of a project is called in `entities`.
pub const KIND: &str = "project";

static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_project_migrations",
    &[
        ("projects", "id", "uuid"),
        ("projects", "icon", "text"),
        ("projects", "about", "text"),
        ("projects", "made_by", "uuid"),
        ("project_things", "project", "uuid"),
        ("project_things", "thing", "uuid"),
        ("project_things", "added_at", "timestamp with time zone"),
    ],
);

type Result<T> = std::result::Result<T, HomeError>;

/// A project, as far as everybody who has it sees the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub icon: String,
    pub about: String,
    /// The person who made it. Nobody else can delete it or decide who has it.
    pub made_by: Option<Uuid>,
    pub audience: Audience,
    pub created_at: Timestamp,
}

impl Project {
    /// Whether this person may delete it, and decide who has it.
    pub fn belongs_to(&self, person: Uuid) -> bool {
        self.audience == Audience::Private || self.made_by.is_none_or(|maker| maker == person)
    }
}

type Row = (Uuid, String, String, String, Option<Uuid>, SqlTimestamp);

const ROWS: &str = "select id, name, icon, about, made_by, e.created_at from projects join entities e using (id)";

/// Puts the tables into a database.
pub async fn furnish(home: Home) -> Result<()> {
    TABLES.furnish(&home).await
}

/// The projects of one person: those of the family, their own, and those of the groups that they are in.
pub struct Projects {
    places: Vec<(Audience, Home)>,
}

impl Projects {
    /// `places` are the databases that this person gets to, and for whom each of them is. A project is looked for in the
    /// first one first, so the one that the fewest people see has to be there.
    pub async fn open(places: Vec<(Audience, Home)>) -> Result<Self> {
        for (_, home) in &places {
            TABLES.furnish(home).await?;
        }
        Ok(Self { places })
    }

    async fn connection(&self, audience: Audience) -> Result<HomeConnection> {
        let place = self.places.iter().find(|(place, _)| *place == audience);
        place.ok_or(HomeError::NoSuchCircle)?.1.connection().await
    }

    /// Those that were made last come first.
    pub async fn all(&self) -> Result<Vec<Project>> {
        let mut all = vec![];
        for (audience, home) in &self.places {
            let rows: Vec<Row> = sqlx::query_as(ROWS).fetch_all(&mut *home.connection().await?).await?;
            all.extend(rows.into_iter().map(|row| project(row, *audience)));
        }
        all.sort_by_key(|project| std::cmp::Reverse(project.created_at));
        Ok(all)
    }

    pub async fn one(&self, id: Uuid) -> Result<Option<Project>> {
        for (audience, home) in &self.places {
            let row: Option<Row> = sqlx::query_as(AssertSqlSafe(format!("{ROWS} where id = $1")))
                .bind(id)
                .fetch_optional(&mut *home.connection().await?)
                .await?;
            if let Some(row) = row {
                return Ok(Some(project(row, *audience)));
            }
        }
        Ok(None)
    }

    pub async fn make(
        &self,
        name: &str,
        icon: &str,
        about: &str,
        made_by: Uuid,
        audience: Audience,
    ) -> Result<Project> {
        let (id, created_at) = (Uuid::now_v7(), Timestamp::now());
        let project = Project {
            id,
            name: name.into(),
            icon: icon.into(),
            about: about.into(),
            made_by: Some(made_by),
            audience,
            created_at,
        };
        self.save(&project, audience).await?;
        Ok(project)
    }

    /// Writes down a project the way it is now. If other people have it from now on than `before`, it moves to their
    /// database.
    pub async fn save(&self, project: &Project, before: Audience) -> Result<()> {
        let mut connection = self.connection(project.audience).await?;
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
        if before == project.audience {
            return Ok(());
        }
        // It is there twice for a moment, which is better than nowhere.
        self.move_things(project).await?;
        self.give_away(project.id, before).await
    }

    /// Others have it from now on. Whoever doesn't any more finds it in the version history neither.
    async fn give_away(&self, id: Uuid, before: Audience) -> Result<()> {
        let mut connection = self.connection(before).await?;
        let mut tx = connection.begin().await?;
        forget(&mut tx, id).await?;
        hub_home::forget_about(&mut tx, &[id]).await?;
        Ok(tx.commit().await?)
    }

    /// Those who have the project now hear of everything in it that they can see. The rest stays with whoever sees it.
    async fn move_things(&self, project: &Project) -> Result<()> {
        for (audience, home) in &self.places {
            let known = things_of(&mut *home.connection().await?, project.id).await?;
            let known: Vec<Uuid> = known.into_iter().map(|(_, id)| id).collect();
            if *audience == project.audience || known.is_empty() {
                continue;
            }
            let theirs = match project.audience {
                Audience::Private => known,
                _ => self.seen_by(project.audience, &known).await?,
            };
            add_to(&mut *self.connection(project.audience).await?, project.id, &theirs).await?;
            let query = sqlx::query("delete from project_things where project = $1 and thing = any($2)");
            query.bind(project.id).bind(&theirs).execute(&mut *home.connection().await?).await?;
        }
        Ok(())
    }

    /// Which of these all of them can see. What is there for everybody at home is there for a group as well.
    async fn seen_by(&self, audience: Audience, things: &[Uuid]) -> Result<Vec<Uuid>> {
        let mut seen = vec![];
        for place in if audience == Audience::Home { vec![audience] } else { vec![Audience::Home, audience] } {
            let known = known_as(&mut *self.connection(place).await?, things).await?;
            seen.extend(known.into_iter().map(|(id, ..)| id));
        }
        Ok(seen)
    }

    /// Whatever belonged to it stays where it is.
    pub async fn remove(&self, project: &Project) -> Result<()> {
        forget(&mut *self.connection(project.audience).await?, project.id).await?;
        for (_, home) in &self.places {
            sqlx::query("delete from project_things where project = $1")
                .bind(project.id)
                .execute(&mut *home.connection().await?)
                .await?;
        }
        Ok(())
    }

    // What belongs to it

    /// What this person knows to belong to it, the newest last.
    pub async fn things(&self, project: Uuid) -> Result<Vec<ProjectThing>> {
        let mut ids = vec![];
        for (_, home) in &self.places {
            ids.extend(things_of(&mut *home.connection().await?, project).await?);
        }
        if ids.is_empty() {
            return Ok(vec![]);
        }
        ids.sort();
        let ids: Vec<Uuid> = ids.into_iter().map(|(_, id)| id).collect();
        let mut things = vec![];
        for (audience, home) in &self.places {
            let known = known_as(&mut *home.connection().await?, &ids).await?;
            things.extend(known.into_iter().map(|(id, kind, name)| ProjectThing {
                id,
                kind,
                name,
                audience: *audience,
            }));
        }
        // Whatever is gone by now is in none of them.
        things.sort_by_key(|thing| ids.iter().position(|id| *id == thing.id));
        things.dedup_by_key(|thing| thing.id);
        Ok(things)
    }

    /// Returns those that are nowhere to be found.
    pub async fn add(&self, project: &Project, things: &[Uuid]) -> Result<Vec<Uuid>> {
        let mut left = things.to_vec();
        let mut for_all = vec![];
        for (audience, home) in &self.places {
            let known = known_as(&mut *home.connection().await?, &left).await?;
            let known: Vec<Uuid> = known.into_iter().map(|(id, ..)| id).collect();
            left.retain(|id| !known.contains(id));
            // Whoever has the project hears of what everybody at home can see, and of what is in the same place.
            if *audience == Audience::Home || project.audience == Audience::Private {
                for_all.extend(known);
            } else {
                add_to(&mut *home.connection().await?, project.id, &known).await?;
            }
        }
        add_to(&mut *self.connection(project.audience).await?, project.id, &for_all).await?;
        Ok(left)
    }

    /// The thing itself stays.
    pub async fn take_out(&self, project: Uuid, thing: Uuid) -> Result<()> {
        for (_, home) in &self.places {
            let query = sqlx::query("delete from project_things where project = $1 and thing = $2");
            query.bind(project).bind(thing).execute(&mut *home.connection().await?).await?;
        }
        Ok(())
    }
}

fn project((id, name, icon, about, made_by, created_at): Row, audience: Audience) -> Project {
    Project { id, name, icon, about, made_by, audience, created_at: created_at.to_jiff() }
}

/// The id, the kind and the name of an entity.
type Known = (Uuid, String, String);

async fn known_as(connection: &mut PgConnection, ids: &[Uuid]) -> Result<Vec<Known>> {
    let query = "select id, kind, name from entities where id = any($1)";
    Ok(sqlx::query_as(query).bind(ids).fetch_all(connection).await?)
}

/// With the time at which each was added.
async fn things_of(connection: &mut PgConnection, project: Uuid) -> Result<Vec<(Timestamp, Uuid)>> {
    let query = "select added_at, thing from project_things where project = $1 order by added_at, thing";
    let things: Vec<(SqlTimestamp, Uuid)> = sqlx::query_as(query).bind(project).fetch_all(connection).await?;
    Ok(things.into_iter().map(|(at, thing)| (at.to_jiff(), thing)).collect())
}

async fn add_to(connection: &mut PgConnection, project: Uuid, things: &[Uuid]) -> Result<()> {
    if !things.is_empty() {
        let query = "insert into project_things (project, thing) select $1, unnest($2::uuid[]) on conflict do nothing";
        sqlx::query(query).bind(project).bind(things).execute(connection).await?;
    }
    Ok(())
}

/// What belonged to it stays where it is.
async fn forget(connection: &mut PgConnection, id: Uuid) -> Result<()> {
    let query = sqlx::query("delete from entities where id = $1 and kind = $2").bind(id).bind(KIND);
    query.execute(connection).await?;
    Ok(())
}
