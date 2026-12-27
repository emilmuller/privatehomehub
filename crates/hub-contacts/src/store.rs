use std::collections::HashMap;

use hub_home::{ForPeople, Home, Tables};
use hub_protocol::{
    Audience,
    contacts::{Contact, ImportedContacts, KnownAs, PersonWays, Way, Ways},
};
use jiff::civil::Date;
use serde_json::{Value, json};
use sqlx::{Connection, FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::Result;

static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_contacts_migrations",
    &[
        ("contacts", "id", "uuid"),
        ("contacts", "about", "text"),
        ("contacts", "birthday", "date"),
        ("contacts", "phones", "jsonb"),
        ("contacts", "emails", "jsonb"),
        ("contacts", "addresses", "jsonb"),
        ("contacts", "links", "jsonb"),
        ("known_people", "id", "uuid"),
        ("known_people", "relation", "text"),
        ("known_people", "emails", "jsonb"),
    ],
)
.for_people(&[ForPeople {
    table: "contacts",
    title: "Contacts",
    about: "How to reach people and businesses, such as phone numbers and addresses",
    kind: "contact",
}]);

/// Puts the table into a database if it needs it.
pub async fn furnish(home: &Home) -> Result<()> {
    Ok(TABLES.furnish(home).await?)
}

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
    added_by: Option<Uuid>,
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
            added_by: self.added_by,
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
    pub async fn open(home: Home, audience: Audience) -> Result<Self> {
        furnish(&home).await?;
        Ok(Self { home, audience })
    }

    pub fn audience(&self) -> Audience {
        self.audience
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    /// Those outside the home, or those who live here. All of them, or only the ones with these ids.
    async fn rows(connection: &mut PgConnection, live_here: bool, only: Option<&[Uuid]>) -> Result<Vec<Row>> {
        Ok(sqlx::query_as(
            "select c.id, e.name, e.added_by, c.about, c.birthday::text, c.phones, c.emails, c.addresses, c.links
             from contacts c join entities e on e.id = c.id
             where exists (select from people p where p.id = c.id) = $1 and ($2::uuid[] is null or c.id = any($2))
             order by lower(e.name), c.id",
        )
        .bind(live_here)
        .bind(only)
        .fetch_all(connection)
        .await?)
    }

    pub async fn contact(&self, id: Uuid) -> Result<Option<Contact>> {
        let rows = Self::rows(&mut *self.home.connection().await?, false, Some(&[id])).await?;
        Ok(rows.into_iter().next().map(|row| row.contact(self.audience)))
    }

    /// What somebody has linked this one with as if it were a person at home, such as the AI with an event.
    pub async fn attends(&self, id: Uuid) -> Result<Vec<Uuid>> {
        let events = sqlx::query_scalar("select to_id from links where from_id = $1 and relation = 'attends'");
        Ok(events.bind(id).fetch_all(&mut *self.home.connection().await?).await?)
    }

    /// The contacts that `person` added when everyone at home could see every new one.
    pub async fn added_openly(&self, person: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select e.id from contacts c join entities e on e.id = c.id
             where e.added_by = $1 and not exists (select from people p where p.id = c.id)
               and e.created_at < (select installed_on from _contacts_migrations where version = 3)
             order by lower(e.name), e.id",
        )
        .bind(person)
        .fetch_all(&mut *self.home.connection().await?)
        .await?)
    }

    /// All of them, or only those with these ids.
    pub async fn contacts(&self, only: Option<&[Uuid]>) -> Result<Vec<Contact>> {
        let rows = Self::rows(&mut *self.home.connection().await?, false, only).await?;
        Ok(rows.into_iter().map(|row| row.contact(self.audience)).collect())
    }

    pub async fn people(&self) -> Result<Vec<PersonWays>> {
        let rows = Self::rows(&mut *self.home.connection().await?, true, None).await?;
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
        let there = Self::rows(&mut tx, false, None).await?;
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

    /// Everybody in this database, with their addresses.
    pub async fn everybody(&self) -> Result<Vec<Somebody>> {
        let rows: Vec<(Uuid, String, Option<Json<Value>>, bool)> = sqlx::query_as(
            "select e.id, e.name, c.emails, p.id is not null
             from entities e left join contacts c on c.id = e.id left join people p on p.id = e.id
             where c.id is not null or p.id is not null",
        )
        .fetch_all(&mut *self.home.connection().await?)
        .await?;
        let audience = self.audience;
        let one = |(id, name, emails, lives_here): (_, _, Option<Json<Value>>, _)| {
            let emails = emails.map(|emails| addresses(&emails)).unwrap_or_default();
            Somebody { id, name, emails, lives_here, audience }
        };
        Ok(rows.into_iter().map(one).collect())
    }

    /// What people are to whoever has this database.
    pub async fn known(&self) -> Result<Vec<KnownAs>> {
        let rows: Vec<(Uuid, String, Json<Value>)> =
            sqlx::query_as("select id, relation, emails from known_people order by id")
                .fetch_all(&mut *self.home.connection().await?)
                .await?;
        Ok(rows.into_iter().map(|(id, relation, emails)| KnownAs { id, relation, emails: ways(&emails) }).collect())
    }

    /// What somebody is to the person. No words at all take it back.
    pub async fn relate(&self, id: Uuid, relation: &str) -> Result<()> {
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        sqlx::query(
            "insert into known_people (id, relation, emails) values ($1, $2, '[]')
             on conflict (id) do update set relation = excluded.relation",
        )
        .bind(id)
        .bind(relation)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from known_people where relation = '' and emails = '[]'").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Takes over whose address this is, or that it is nobody's any more. What `relation` leaves out stays as it is.
    pub async fn introduce(&self, address: &str, whose: Option<&Whose>, relation: Option<&str>) -> Result<()> {
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        let (none, more) = (json!([]), json!([Way { label: String::new(), value: address.to_owned() }]));
        let (id, theirs, own) = match whose {
            None => (None, &none, &none),
            Some(Whose::New(contact)) => (Some(contact.id), &none, &none),
            Some(Whose::Own(id)) => (Some(*id), &more, &none),
            Some(Whose::Shared(id)) => (Some(*id), &none, &more),
            Some(Whose::Known(id)) => (Some(*id), &none, &none),
        };
        // It is only ever the address of one.
        for table in ["contacts", "known_people"] {
            let rows: Vec<(Uuid, Json<Value>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "select id, emails from {table} where emails::text ilike '%' || $1 || '%' for update"
            )))
            .bind(escaped(address))
            .fetch_all(&mut *tx)
            .await?;
            for (other, emails) in rows.into_iter().filter(|(other, _)| Some(*other) != id) {
                let left: Vec<Way> =
                    ways(&emails).into_iter().filter(|way| !way.value.trim().eq_ignore_ascii_case(address)).collect();
                sqlx::query(sqlx::AssertSqlSafe(format!("update {table} set emails = $2 where id = $1")))
                    .bind(other)
                    .bind(json(&left))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        if let Some(Whose::New(contact)) = whose {
            write(&mut tx, contact).await?;
        }
        if let Some(id) = id {
            sqlx::query("update contacts set emails = emails || $2 where id = $1")
                .bind(id)
                .bind(Json(theirs))
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "insert into known_people (id, relation, emails) values ($1, coalesce($2, ''), $3)
                 on conflict (id) do update set relation = coalesce($2, known_people.relation),
                     emails = known_people.emails || excluded.emails",
            )
            .bind(id)
            .bind(relation)
            .bind(Json(own))
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("delete from known_people where relation = '' and emails = '[]'").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Whom somebody means in their own database.
pub enum Whose {
    New(Contact),
    /// A contact in this database, so the address goes right to it.
    Own(Uuid),
    /// Others see this one, and must not learn of the address.
    Shared(Uuid),
    /// The address is with them already.
    Known(Uuid),
}

/// Somebody who can be reached, or who lives here.
#[derive(Debug, Clone)]
pub struct Somebody {
    pub id: Uuid,
    pub name: String,
    /// In small letters.
    pub emails: Vec<String>,
    pub lives_here: bool,
    pub audience: Audience,
}

fn addresses(list: &Value) -> Vec<String> {
    ways(list).into_iter().map(|way| way.value.trim().to_lowercase()).collect()
}

/// Written so that nothing in it means something to `like`.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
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
