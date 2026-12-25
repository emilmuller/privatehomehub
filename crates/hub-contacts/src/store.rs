use std::collections::HashMap;

use hub_home::{Home, Part};
use hub_protocol::{
    Audience,
    contacts::{Contact, ImportedContacts, PersonWays, Way, Ways},
};
use jiff::civil::Date;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, FromRow, PgConnection, migrate::Migrator, types::Json};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::Result;

fn migrations() -> Migrator {
    sqlx::migrate!()
}

/// The feature has a list of its own of what was done, because others keep theirs in the same database.
const DONE: &str = "_contacts_migrations";
/// What the queries below use.
const NEEDED: &[Part] = &[
    ("contacts", "id", "uuid"),
    ("contacts", "about", "text"),
    ("contacts", "birthday", "date"),
    ("contacts", "phones", "jsonb"),
    ("contacts", "emails", "jsonb"),
    ("contacts", "addresses", "jsonb"),
    ("contacts", "links", "jsonb"),
];

/// The contacts in one database.
pub struct Store {
    home: Home,
    audience: Audience,
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    name: String,
    about: String,
    birthday: Option<String>,
    phones: Json<Value>,
    emails: Json<Value>,
    addresses: Json<Value>,
    links: Json<Value>,
}

impl Row {
    fn ways(&self) -> Ways {
        Ways {
            phones: ways(&self.phones),
            emails: ways(&self.emails),
            addresses: ways(&self.addresses),
            links: ways(&self.links),
        }
    }

    fn contact(self, audience: Audience) -> Contact {
        Contact {
            ways: self.ways(),
            id: self.id,
            audience,
            name: self.name,
            about: self.about,
            birthday: self.birthday.and_then(|day| day.parse().ok()),
        }
    }
}

/// The AI writes these lists too, and may write them in a shorter way.
fn ways(list: &Value) -> Vec<Way> {
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    let way = |value: &Value| match value {
        Value::Object(fields) => match fields.get("value").and_then(text) {
            Some(value) => Some(Way { label: fields.get("label").and_then(text).unwrap_or_default(), value }),
            // Such as {"Work": "+47 22 33 44 55"}.
            None => fields.iter().find_map(|(label, value)| Some(Way { label: label.clone(), value: text(value)? })),
        },
        value => text(value).map(|value| Way { label: String::new(), value }),
    };
    match list {
        Value::Array(all) => all.iter().filter_map(way).collect(),
        Value::Null => Vec::new(),
        one => way(one).into_iter().collect(),
    }
}

impl Store {
    /// Creates or updates the table if it needs it. Cheap after the first time, so it is done for every request: going
    /// back to an old restore point can take it away while the hub runs.
    pub async fn open(home: Home, audience: Audience) -> Result<Self> {
        Self::prepare(&home).await?;
        Ok(Self { home, audience })
    }

    pub fn audience(&self) -> Audience {
        self.audience
    }

    pub async fn prepare(home: &Home) -> Result<()> {
        /// Only one at a time, so that nobody sees half of it.
        static PREPARING: Mutex<()> = Mutex::const_new(());
        home.needs(NEEDED);
        if !Self::is_ready(home).await? {
            let _one = PREPARING.lock().await;
            if !Self::is_ready(home).await? {
                home.update(migrations(), DONE).await?;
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
        let done = format!("select max(version) from {DONE} where success");
        let done: Option<i64> = sqlx::query_scalar(AssertSqlSafe(done)).fetch_one(&mut *connection).await?;
        Ok(done >= migrations().iter().map(|migration| migration.version).max())
    }

    /// Those outside the home, or those who live here.
    async fn rows(connection: &mut PgConnection, live_here: bool) -> Result<Vec<Row>> {
        Ok(sqlx::query_as(
            "select c.id, e.name, c.about, c.birthday::text, c.phones, c.emails, c.addresses, c.links
             from contacts c join entities e on e.id = c.id
             where exists (select from people p where p.id = c.id) = $1 order by lower(e.name), c.id",
        )
        .bind(live_here)
        .fetch_all(connection)
        .await?)
    }

    pub async fn contacts(&self) -> Result<Vec<Contact>> {
        let rows = Self::rows(&mut *self.home.connection().await?, false).await?;
        Ok(rows.into_iter().map(|row| row.contact(self.audience)).collect())
    }

    pub async fn people(&self) -> Result<Vec<PersonWays>> {
        let rows = Self::rows(&mut *self.home.connection().await?, true).await?;
        Ok(rows.into_iter().map(|row| PersonWays { person: row.id, ways: row.ways() }).collect())
    }

    pub async fn save(&self, contact: &Contact) -> Result<()> {
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        write(&mut tx, contact).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether there was one. Somebody who lives here is never removed like this.
    pub async fn remove(&self, id: Uuid) -> Result<bool> {
        let gone = sqlx::query(
            "delete from entities where id = $1 and exists (select from contacts c where c.id = $1)
                 and not exists (select from people p where p.id = $1)",
        )
        .bind(id)
        .execute(&mut *self.home.connection().await?)
        .await?;
        Ok(gone.rows_affected() > 0)
    }

    /// Whether they live here.
    pub async fn save_person(&self, PersonWays { person, ways }: &PersonWays) -> Result<bool> {
        let saved = sqlx::query(
            "insert into contacts (id, phones, emails, addresses, links) select id, $2, $3, $4, $5 from people where id = $1
             on conflict (id) do update set phones = excluded.phones, emails = excluded.emails,
                 addresses = excluded.addresses, links = excluded.links",
        )
        .bind(person)
        .bind(json(&ways.phones))
        .bind(json(&ways.emails))
        .bind(json(&ways.addresses))
        .bind(json(&ways.links))
        .execute(&mut *self.home.connection().await?)
        .await?;
        Ok(saved.rows_affected() > 0)
    }

    /// All of them or none.
    pub async fn import(&self, cards: Vec<Contact>) -> Result<ImportedContacts> {
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        let there = Self::rows(&mut tx, false).await?;
        let mut there: HashMap<String, Contact> =
            there.into_iter().map(|row| (row.name.to_lowercase(), row.contact(self.audience))).collect();
        let mut counts = ImportedContacts::default();
        for card in cards {
            let Some(known) = there.get_mut(&card.name.to_lowercase()) else {
                write(&mut tx, &card).await?;
                counts.added += 1;
                there.insert(card.name.to_lowercase(), card);
                continue;
            };
            let before = known.clone();
            known.ways.join(card.ways);
            known.birthday = known.birthday.or(card.birthday);
            if known.about.is_empty() {
                known.about = card.about;
            }
            if *known == before {
                counts.known += 1;
            } else {
                write(&mut tx, known).await?;
                counts.updated += 1;
            }
        }
        tx.commit().await?;
        Ok(counts)
    }

    /// Names with addresses, those that begin like this first.
    pub async fn emails(&self, beginning: &str) -> Result<Vec<(String, String)>> {
        // Written so that nothing in it means something to `like`.
        let words = beginning.trim().replace(['%', '_', '\\'], "").to_lowercase();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, Json<Value>)> = sqlx::query_as(
            "select e.name, c.emails from contacts c join entities e on e.id = c.id
             where c.emails <> '[]' and (e.name ilike '%' || $1 || '%' or c.emails::text ilike '%' || $1 || '%')
             order by e.name ilike $1 || '%' desc, lower(e.name) limit 20",
        )
        .bind(&words)
        .fetch_all(&mut *self.home.connection().await?)
        .await?;
        let of_one = |(name, emails): (String, Json<Value>)| {
            let is_named = name.to_lowercase().contains(&words);
            let fits = ways(&emails).into_iter().map(|way| way.value);
            let fits = fits.filter(|value| is_named || value.to_lowercase().contains(&words));
            fits.map(|value| (name.clone(), value)).collect::<Vec<_>>()
        };
        Ok(rows.into_iter().flat_map(of_one).collect())
    }
}

fn json(ways: &[Way]) -> Json<Value> {
    Json(json!(ways))
}

/// Never touches somebody who lives here, and nothing that is there for something else.
async fn write(tx: &mut PgConnection, contact: &Contact) -> Result<()> {
    let Contact { id, name, about, birthday, ways, .. } = contact;
    let written = sqlx::query(
        "insert into entities (id, kind, name) values ($1, 'contact', $2)
         on conflict (id) do update set name = excluded.name, updated_at = now()
             where exists (select from contacts c where c.id = $1) and not exists (select from people p where p.id = $1)",
    )
    .bind(id)
    .bind(name)
    .execute(&mut *tx)
    .await?;
    if written.rows_affected() == 0 {
        return Err(crate::ContactsError::NotFound);
    }
    sqlx::query(
        "insert into contacts (id, about, birthday, phones, emails, addresses, links)
         values ($1, $2, $3::text::date, $4, $5, $6, $7)
         on conflict (id) do update set about = excluded.about, birthday = excluded.birthday, phones = excluded.phones,
             emails = excluded.emails, addresses = excluded.addresses, links = excluded.links",
    )
    .bind(id)
    .bind(about)
    .bind(birthday.as_ref().map(Date::to_string))
    .bind(json(&ways.phones))
    .bind(json(&ways.emails))
    .bind(json(&ways.addresses))
    .bind(json(&ways.links))
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_understands_what_the_ai_wrote() {
        let list = json!([{ "label": "Work", "value": "1" }, "2", { "Home": "3" }, { "value": 4 }, null, []]);
        let way = |label: &str, value: &str| Way { label: label.into(), value: value.into() };
        assert_eq!(ways(&list), [way("Work", "1"), way("", "2"), way("Home", "3"), way("", "4")]);
        assert_eq!(ways(&json!("5")), [way("", "5")]);
    }
}
