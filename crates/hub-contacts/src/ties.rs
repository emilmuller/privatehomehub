//! What people from outside the home and organizations belong to, such as the events that they are guests of.
//!
//! An event is for some people, and a contact for others. Only those who can see both get to know that the contact comes to
//! the event. It's the same with a person and the organization they belong to. So this is in neither of their databases, where the others or the AI could come across it, but in one that
//! only the server reads. Whoever asks here brings along what somebody can see, see [`known_in`].
//!
//! Nothing has to follow when somebody shares a contact or moves an event. What is deleted leaves its ties behind, so that
//! they are there again when somebody undoes that.

use futures::future::try_join_all;
use hub_home::Home;
use hub_protocol::{
    Audience,
    calendar::Reply,
    contacts::{Belongs, Contact},
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{Contacts, Result, store::Store};

/// Cheap to clone.
#[derive(Clone)]
pub struct Ties(pub(crate) PgPool);

/// A contact, and what it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tie {
    pub contact: Uuid,
    pub thing: Uuid,
    /// What they said about coming to it. Nothing if nobody asked them.
    pub reply: Option<Reply>,
    /// The person who has invited them by mail.
    pub invited_by: Option<Uuid>,
}

type TieRow = (Uuid, Uuid, Option<String>, Option<Uuid>);

impl Tie {
    /// Nobody has asked them about it.
    pub fn new(contact: Uuid, thing: Uuid) -> Self {
        Self { contact, thing, reply: None, invited_by: None }
    }

    fn read((contact, thing, reply, invited_by): TieRow) -> Self {
        let reply = reply.and_then(|reply| match reply.as_str() {
            "waiting" => Some(Reply::Waiting),
            "yes" => Some(Reply::Yes),
            "maybe" => Some(Reply::Maybe),
            "no" => Some(Reply::No),
            _ => None,
        });
        Self { reply, invited_by, ..Self::new(contact, thing) }
    }
}

fn word(reply: Reply) -> &'static str {
    match reply {
        Reply::Waiting => "waiting",
        Reply::Yes => "yes",
        Reply::Maybe => "maybe",
        Reply::No => "no",
    }
}

impl Ties {
    pub async fn open(pool: PgPool) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!("./ties"), &pool).await?;
        Ok(Self(pool))
    }

    /// All contacts that belong to one of these, in the order they were added.
    pub async fn to(&self, things: &[Uuid]) -> Result<Vec<Tie>> {
        let ties =
            "select contact, thing, reply, invited_by from ties where thing = any($1) order by created_at, contact";
        let ties: Vec<TieRow> = sqlx::query_as(ties).bind(things).fetch_all(&self.0).await?;
        Ok(ties.into_iter().map(Tie::read).collect())
    }

    /// Everything that one of these contacts belongs to.
    pub async fn of(&self, contacts: &[Uuid]) -> Result<Vec<Tie>> {
        let ties =
            "select contact, thing, reply, invited_by from ties where contact = any($1) order by created_at, thing";
        let ties: Vec<TieRow> = sqlx::query_as(ties).bind(contacts).fetch_all(&self.0).await?;
        Ok(ties.into_iter().map(Tie::read).collect())
    }

    /// `by` is the person who does it.
    pub async fn change(&self, thing: Uuid, add: &[Uuid], remove: &[Uuid], by: Uuid) -> Result<()> {
        let mut tx = self.0.begin().await?;
        sqlx::query("delete from ties where thing = $1 and contact = any($2)")
            .bind(thing)
            .bind(remove)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into ties (contact, thing, added_by) select contact, $1, $3 from unnest($2::uuid[]) contact
             on conflict do nothing",
        )
        .bind(thing)
        .bind(add)
        .bind(by)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// What these contacts say about coming. `invited_by` is the person who has asked them by mail, if somebody has.
    pub async fn reply(
        &self,
        things: &[Uuid],
        contacts: &[Uuid],
        reply: Option<Reply>,
        invited_by: Option<Uuid>,
    ) -> Result<()> {
        sqlx::query("update ties set reply = $3, invited_by = $4 where thing = any($1) and contact = any($2)")
            .bind(things)
            .bind(contacts)
            .bind(reply.map(word))
            .bind(invited_by)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    /// Nobody can see these contacts any more, and nobody can bring them back.
    async fn forget(&self, contacts: &[Uuid]) -> Result<()> {
        sqlx::query("delete from ties where contact = any($1)").bind(contacts).execute(&self.0).await?;
        sqlx::query("delete from belongs where person = any($1) or organization = any($1)")
            .bind(contacts)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    /// Who belongs to one of these organizations, by when somebody said so.
    pub async fn belong(&self, organizations: &[Uuid]) -> Result<Vec<Belongs>> {
        let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
            "select person, organization, role from belongs where organization = any($1) order by created_at, person",
        )
        .bind(organizations)
        .fetch_all(&self.0)
        .await?;
        Ok(rows.into_iter().map(|(person, organization, role)| Belongs { person, organization, role }).collect())
    }

    /// `by` is the person who says so.
    pub(crate) async fn say_belongs(&self, one: &Belongs, by: Uuid) -> Result<()> {
        sqlx::query(
            "insert into belongs (person, organization, role, added_by) values ($1, $2, $3, $4)
             on conflict (organization, person) do update set role = excluded.role",
        )
        .bind(one.person)
        .bind(one.organization)
        .bind(&one.role)
        .bind(by)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    /// Whether they did belong to it.
    pub(crate) async fn leaves(&self, organization: Uuid, person: Uuid) -> Result<bool> {
        let gone = sqlx::query("delete from belongs where organization = $1 and person = $2")
            .bind(organization)
            .bind(person)
            .execute(&self.0)
            .await?;
        Ok(gone.rows_affected() > 0)
    }

    /// Nobody can belong to a person, and an organization belongs to nothing.
    pub(crate) async fn turned(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from belongs where person = $1 or organization = $1").bind(id).execute(&self.0).await?;
        Ok(())
    }

    /// What somebody comes to. From now on, that is not here any more.
    pub(crate) async fn take(&self, contact: Uuid) -> Result<Vec<Tie>> {
        let gone = "delete from ties where contact = $1 returning contact, thing, reply, invited_by";
        let gone: Vec<TieRow> = sqlx::query_as(gone).bind(contact).fetch_all(&self.0).await?;
        Ok(gone.into_iter().map(Tie::read).collect())
    }

    /// Whatever belongs to `from` belongs to `to` as well, also what whoever does this cannot see. If `to` is a part of it,
    /// what they said counts for that too. Otherwise nobody has asked them about it yet.
    pub async fn copy(&self, from: Uuid, to: Uuid, is_part: bool) -> Result<()> {
        sqlx::query(
            "insert into ties (contact, thing, added_by, created_at, reply, invited_by)
             select contact, $2, added_by, created_at, case when $3 then reply end, case when $3 then invited_by end
             from ties where thing = $1 on conflict do nothing",
        )
        .bind(from)
        .bind(to)
        .bind(is_part)
        .execute(&self.0)
        .await?;
        Ok(())
    }
}

impl Contacts {
    /// Forgets what the contacts belong to that only this account or circle could see. Their database goes after this.
    pub async fn forget_owner(&self, owner: Uuid) -> Result<()> {
        let contacts: Vec<Uuid> = self.names(Some(owner)).await?.into_iter().map(|(id, _)| id).collect();
        self.ties.forget_pictures(&contacts).await?;
        self.ties.forget(&contacts).await
    }
}

/// The contacts in these databases, or those of them with these ids. Whoever calls this has made sure that somebody may see
/// all of them.
pub async fn known_in(homes: Vec<(Audience, Home)>, only: Option<&[Uuid]>) -> Result<Vec<Contact>> {
    let stores = homes.into_iter().map(|(audience, home)| Store::new(home, audience));
    Ok(try_join_all(stores.map(async |store| store.contacts(only).await)).await?.concat())
}
