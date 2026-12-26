use std::collections::HashMap;

use hub_home::{Home, Someone, Tables, stand_in, turn_into};
use hub_protocol::{
    Audience,
    contacts::{Contact, ImportedContacts, Is, KnownAs, PersonWays, Way, Ways},
};
use jiff::civil::Date;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::Result;

static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_contacts_migrations",
    &[
        ("people", "about", "text"),
        ("people", "birthday", "date"),
        ("people", "phones", "jsonb"),
        ("people", "emails", "jsonb"),
        ("people", "addresses", "jsonb"),
        ("people", "links", "jsonb"),
        ("organizations", "about", "text"),
        ("organizations", "hours", "text"),
        ("organizations", "phones", "jsonb"),
        ("organizations", "emails", "jsonb"),
        ("organizations", "addresses", "jsonb"),
        ("organizations", "links", "jsonb"),
        ("known_people", "id", "uuid"),
        ("known_people", "relation", "text"),
        ("known_people", "emails", "jsonb"),
    ],
);

/// Everybody in a database who is not at home, and every organization there. Whoever only stands in for somebody is left out.
const OTHERS: &str = "
    select id, false as is_organization, about, birthday::text as birthday, '' as hours, phones, emails, addresses, links
    from people where not at_home and not stands_in
    union all
    select id, true, about, null, hours, phones, emails, addresses, links from organizations where not stands_in";

/// Brings the tables of a database up to date.
pub async fn furnish(home: &Home) -> Result<()> {
    Ok(TABLES.furnish(home).await?)
}

/// Everybody whom one database knows.
pub struct Store {
    home: Home,
    audience: Audience,
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    name: String,
    is_organization: bool,
    about: String,
    birthday: Option<String>,
    hours: String,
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
            is: if self.is_organization { Is::Organization } else { Is::Person },
            name: self.name,
            about: self.about,
            birthday: self.birthday.and_then(|day| day.parse().ok()),
            hours: self.hours,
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

    /// All of the others, or only those with these ids.
    async fn rows(connection: &mut PgConnection, only: Option<&[Uuid]>) -> Result<Vec<Row>> {
        let rows = format!(
            "select k.*, e.name, e.added_by from ({OTHERS}) k join entities e on e.id = k.id
             where $1::uuid[] is null or k.id = any($1) order by lower(e.name), k.id"
        );
        Ok(sqlx::query_as(AssertSqlSafe(rows)).bind(only).fetch_all(connection).await?)
    }

    pub async fn contact(&self, id: Uuid) -> Result<Option<Contact>> {
        let rows = Self::rows(&mut *self.home.connection().await?, Some(&[id])).await?;
        Ok(rows.into_iter().next().map(|row| row.contact(self.audience)))
    }

    /// What somebody has linked this one with as if they were at home, such as the AI with an event.
    pub async fn attends(&self, id: Uuid) -> Result<Vec<Uuid>> {
        let events = sqlx::query_scalar("select to_id from links where from_id = $1 and relation = 'attends'");
        Ok(events.bind(id).fetch_all(&mut *self.home.connection().await?).await?)
    }

    /// Whom `person` added when everyone at home could see every new one.
    pub async fn added_openly(&self, person: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select e.id from entities e
             where e.added_by = $1
               and (exists (select from people p where p.id = e.id and not p.at_home and not p.stands_in)
                   or exists (select from organizations o where o.id = e.id and not o.stands_in))
               and e.created_at < (select installed_on from _contacts_migrations where version = 3)
             order by lower(e.name), e.id",
        )
        .bind(person)
        .fetch_all(&mut *self.home.connection().await?)
        .await?)
    }

    /// All of them, or only those with these ids.
    pub async fn contacts(&self, only: Option<&[Uuid]>) -> Result<Vec<Contact>> {
        let rows = Self::rows(&mut *self.home.connection().await?, only).await?;
        Ok(rows.into_iter().map(|row| row.contact(self.audience)).collect())
    }

    /// How to reach those at home.
    pub async fn people(&self) -> Result<Vec<PersonWays>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select p.id, false as is_organization, p.about, null::text as birthday, '' as hours, p.phones, p.emails,
                 p.addresses, p.links, e.name, e.added_by
             from people p join entities e on e.id = p.id where p.at_home order by p.id",
        )
        .fetch_all(&mut *self.home.connection().await?)
        .await?;
        let ways = rows.into_iter().map(|row| PersonWays { person: row.id, ways: row.ways() });
        Ok(ways.filter(|person| !person.ways.is_empty()).collect())
    }

    pub async fn save(&self, contact: &Contact) -> Result<()> {
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        write(&mut tx, contact).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether there was one. Somebody at home is never removed like this.
    pub async fn remove(&self, id: Uuid) -> Result<bool> {
        let gone = sqlx::query(
            "delete from entities where id = $1
                 and (exists (select from people p where p.id = $1 and not p.at_home and not p.stands_in)
                     or exists (select from organizations o where o.id = $1 and not o.stands_in))",
        )
        .bind(id)
        .execute(&mut *self.home.connection().await?)
        .await?;
        Ok(gone.rows_affected() > 0)
    }

    /// Whether they are at home.
    pub async fn save_person(&self, PersonWays { person, ways }: &PersonWays) -> Result<bool> {
        let saved = sqlx::query(
            "update people set phones = $2, emails = $3, addresses = $4, links = $5 where id = $1 and at_home",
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
        let there = Self::rows(&mut tx, None).await?;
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
            *known = known.clone().clean();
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
        let rows: Vec<(Uuid, String, Json<Value>, bool, bool)> = sqlx::query_as(
            "select e.id, e.name, k.emails, k.at_home, k.is_organization
             from (select id, emails, at_home, false as is_organization from people where not stands_in
                   union all select id, emails, false, true from organizations where not stands_in) k
             join entities e on e.id = k.id",
        )
        .fetch_all(&mut *self.home.connection().await?)
        .await?;
        let audience = self.audience;
        let one = |(id, name, emails, lives_here, is_organization): (_, _, Json<Value>, _, bool)| Somebody {
            id,
            name,
            is: if is_organization { Is::Organization } else { Is::Person },
            emails: addresses(&emails),
            lives_here,
            audience,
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
    pub async fn relate(&self, who: &Someone, relation: &str) -> Result<()> {

        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        // They may be in the database of others.
        stand_in(&mut tx, std::slice::from_ref(who)).await?;
        sqlx::query(
            "insert into known_people (id, relation, emails) values ($1, $2, '[]')
             on conflict (id) do update set relation = excluded.relation",
        )
        .bind(who.id)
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
            Some(Whose::Shared(who)) => (Some(who.id), &none, &more),
            Some(Whose::Known(who)) => (Some(who.id), &none, &none),
        };
        // It is only ever the address of one.
        for table in ["people", "organizations", "known_people"] {
            let rows: Vec<(Uuid, Json<Value>)> = sqlx::query_as(AssertSqlSafe(format!(
                "select id, emails from {table} where emails::text ilike '%' || $1 || '%' for update"
            )))
            .bind(escaped(address))
            .fetch_all(&mut *tx)
            .await?;
            for (other, emails) in rows.into_iter().filter(|(other, _)| Some(*other) != id) {
                let left: Vec<Way> =
                    ways(&emails).into_iter().filter(|way| !way.value.trim().eq_ignore_ascii_case(address)).collect();
                sqlx::query(AssertSqlSafe(format!("update {table} set emails = $2 where id = $1")))
                    .bind(other)
                    .bind(json(&left))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        match whose {
            Some(Whose::New(contact)) => write(&mut tx, contact).await?,
            Some(Whose::Shared(who) | Whose::Known(who)) => stand_in(&mut tx, std::slice::from_ref(who)).await?,
            _ => {}
        }
        if let Some(id) = id {
            for table in ["people", "organizations"] {
                sqlx::query(AssertSqlSafe(format!("update {table} set emails = emails || $2 where id = $1")))
                    .bind(id)
                    .bind(Json(theirs))
                    .execute(&mut *tx)
                    .await?;
            }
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
    /// Somebody in this database, so the address goes right to them.
    Own(Uuid),
    /// Others see this one, and must not learn of the address.
    Shared(Someone),
    /// The address is with them already.
    Known(Someone),
}

/// Somebody, or an organization, by name and address.
#[derive(Debug, Clone)]
pub struct Somebody {
    pub id: Uuid,
    pub name: String,
    pub is: Is,
    /// In small letters.
    pub emails: Vec<String>,
    pub lives_here: bool,
    pub audience: Audience,
}

impl Somebody {
    pub fn someone(&self) -> Someone {
        Someone { id: self.id, name: self.name.clone(), is: self.is, at_home: self.lives_here }
    }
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

/// Never touches somebody at home, and nothing that is there for something else.
async fn write(tx: &mut PgConnection, contact: &Contact) -> Result<()> {
    let Contact { id, is, name, about, birthday, hours, ways, .. } = contact;
    if let Some(before) = Store::rows(tx, Some(&[*id])).await?.first()
        && before.is_organization == is.is_person()
    {
        turn_into(tx, *id, *is).await?;
    }
    let written = sqlx::query(
        "insert into entities (id, kind, name) values ($1, $2, $3)
         on conflict (id) do update set name = excluded.name, updated_at = now()
             where exists (select from people p where p.id = $1 and not p.at_home and not p.stands_in)
                 or exists (select from organizations o where o.id = $1 and not o.stands_in)",
    )
    .bind(id)
    .bind(is.kind())
    .bind(name)
    .execute(&mut *tx)
    .await?;
    if written.rows_affected() == 0 {
        return Err(crate::ContactsError::NotFound);
    }
    let (table, own) = match is {
        Is::Person => ("people", "birthday"),
        Is::Organization => ("organizations", "hours"),
    };
    let value = if is.is_person() { "$3::text::date" } else { "coalesce($3, '')" };
    sqlx::query(AssertSqlSafe(format!(
        "insert into {table} (id, about, {own}, phones, emails, addresses, links) values ($1, $2, {value}, $4, $5, $6, $7)
         on conflict (id) do update set about = excluded.about, {own} = excluded.{own}, phones = excluded.phones,
             emails = excluded.emails, addresses = excluded.addresses, links = excluded.links"
    )))
    .bind(id)
    .bind(about)
    .bind(if is.is_person() { birthday.as_ref().map(Date::to_string) } else { Some(hours.clone()) })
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
