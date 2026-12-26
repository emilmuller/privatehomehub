use std::sync::Arc;

use hub_blobs::Key;
use hub_home::Entry;
use hub_index::{Touch, gone, touched};
use hub_protocol::{Audience, Circle};
use uuid::Uuid;

use crate::{Files, FilesError, Result, findable::NAME};

/// One person looking at files. Holds the only audiences they belong to: the home, themselves and their circles.
#[derive(Clone, Debug)]
pub struct Viewer {
    pub user: Uuid,
    pub person: Uuid,
    pub is_owner: bool,
    sees: Arc<[Sees]>,
    /// Whether what they add now comes from somebody who does not live here.
    pub(crate) hands_on: bool,
}

/// An audience that somebody belongs to.
#[derive(Clone, Debug)]
struct Sees {
    space: Audience,
    id: Uuid,
    /// Who else does, if it is a circle.
    people: Vec<Uuid>,
}

impl Viewer {
    /// Somebody from another home, who only sees what belongs to this audience.
    pub(crate) fn guest(audience: Uuid) -> Self {
        Self {
            user: Uuid::nil(),
            person: Uuid::nil(),
            is_owner: false,
            sees: [Sees { space: Audience::Home, id: audience, people: vec![] }].into(),
            hands_on: false,
        }
    }

    /// The same person, who adds something that somebody made who does not live here, such as a file from a mail. The
    /// search says so, and nobody takes what is written in there for something that the family knows.
    pub fn handing_on(self) -> Self {
        Self { hands_on: true, ..self }
    }

    /// Whoever is not in a circle does not hear that there is one.
    pub(crate) fn audience(&self, space: Audience) -> Result<Uuid> {
        self.sees.iter().find(|one| one.space == space).map(|one| one.id).ok_or(FilesError::NotFound)
    }

    /// For `audience = any($1)`.
    pub(crate) fn audiences(&self) -> Vec<Uuid> {
        self.sees.iter().map(|one| one.id).collect()
    }

    /// Every audience whose files they see, with its id: the family, themselves, and each group that they are in.
    pub fn spaces(&self) -> impl Iterator<Item = (Audience, Uuid)> {
        self.sees.iter().map(|one| (one.space, one.id))
    }

    /// Another one as soon as they belong to other audiences.
    pub(crate) fn mark(&self) -> u64 {
        let (high, low) = self.sees.iter().fold(Uuid::nil().as_u64_pair(), |(high, low), one| {
            let (h, l) = one.id.as_u64_pair();
            (high ^ h, low ^ l)
        });
        high ^ low
    }

    pub(crate) fn space(&self, audience: Uuid) -> Audience {
        self.sees.iter().find(|one| one.id == audience).map_or(Audience::Private, |one| one.space)
    }

    /// Where the search has what belongs to this audience.
    fn shelf(&self, audience: Uuid) -> hub_index::Audience {
        match self.space(audience) {
            Audience::Home => hub_index::Audience::Home,
            Audience::Private => hub_index::Audience::Own(self.user),
            Audience::Circle(id) => hub_index::Audience::Own(id),
        }
    }

    /// Tells whoever watches that something of this audience is new, different or gone.
    pub(crate) fn touched(&self, id: Uuid, audience: Uuid, how: Touch) {
        touched(NAME, id, how, Some(self.shelf(audience)));
    }

    /// The same for what is deleted now, with its kind and its name.
    pub(crate) fn deleted(&self, id: Uuid, audience: Uuid, was: (&str, &str)) {
        gone(NAME, id, was, Some(self.shelf(audience)));
    }

    /// Whether somebody who can see what is in one of them cannot see what is in the other.
    pub(crate) fn takes_away(&self, from: Uuid, to: Audience) -> bool {
        let people = |space: Audience| {
            let sees = self.sees.iter().find(|one| one.space == space);
            sees.map(|sees| sees.people.as_slice()).unwrap_or_default()
        };
        match (self.space(from), to) {
            (_, Audience::Home) | (Audience::Private, _) => false,
            (Audience::Home, _) => true,
            (from, Audience::Private) => people(from).iter().any(|person| *person != self.person),
            (from, to) => people(from).iter().any(|person| !people(to).contains(person)),
        }
    }
}

impl Files {
    pub async fn viewer(&self, user: Uuid, person: Uuid, is_owner: bool) -> Result<Viewer> {
        let circles = self.0.private_homes.circles().of(person).into_iter();
        let circles = circles.map(|circle| (Audience::Circle(circle.id), Some(circle.id), circle.people));
        let own = [(Audience::Home, None, vec![]), (Audience::Private, Some(user), vec![])];
        let wanted: Vec<_> = own.into_iter().chain(circles).collect();
        let owners: Vec<Uuid> = wanted.iter().filter_map(|(_, owner, _)| *owner).collect();
        let there: Vec<(Option<Uuid>, Uuid)> =
            sqlx::query_as("select owner, id from audiences where owner is null or owner = any($1)")
                .bind(owners)
                .fetch_all(&self.0.pool)
                .await?;
        let mut sees = Vec::with_capacity(wanted.len());
        for (space, owner, people) in wanted {
            let id = match there.iter().find(|(known, _)| *known == owner) {
                Some((_, id)) => *id,
                None => self.audience_of(owner).await?,
            };
            sees.push(Sees { space, id, people });
        }
        Ok(Viewer { user, person, is_owner, sees: sees.into(), hands_on: false })
    }

    /// Nobody in particular, who only sees what belongs to everybody at home.
    pub async fn viewer_of_the_home(&self) -> Result<Viewer> {
        let household = self.audience_of(None).await?;
        Ok(Viewer::guest(household))
    }

    /// Nobody in particular, who sees what is in this circle and what belongs to everybody at home. For whoever only works
    /// for the circle, what is in there is the own.
    pub async fn viewer_of_a_circle(&self, circle: Uuid) -> Result<Viewer> {
        self.viewer(circle, Uuid::nil(), false).await
    }

    /// The people in the chat of a circle together, who see what is in the circle and what belongs to everybody at home.
    pub async fn viewer_of_a_chat(&self, circle: &Circle) -> Result<Viewer> {
        let household = self.audience_of(None).await?;
        let own = self.audience_of(Some(circle.id)).await?;
        let people = circle.people.clone();
        let sees = [
            Sees { space: Audience::Home, id: household, people: vec![] },
            Sees { space: Audience::Circle(circle.id), id: own, people },
        ];
        Ok(Viewer { sees: sees.into(), ..Viewer::guest(household) })
    }

    /// `owner` is an account or a circle, or nobody for what everybody at home can see.
    pub(crate) async fn audience_of(&self, owner: Option<Uuid>) -> Result<Uuid> {
        const FIND: &str = "select id from audiences where owner is not distinct from $1";
        if let Some(id) = sqlx::query_scalar(FIND).bind(owner).fetch_optional(&self.0.pool).await? {
            return Ok(id);
        }
        let key = self.0.key.wrap(&Key::generate()?)?;
        sqlx::query("insert into audiences (owner, wrapped_key) values ($1, $2) on conflict (owner) do nothing")
            .bind(owner)
            .bind(key)
            .execute(&self.0.pool)
            .await?;
        Ok(sqlx::query_scalar(FIND).bind(owner).fetch_one(&self.0.pool).await?)
    }

    /// Writes down for whoever can see something what the hub did with it by itself.
    pub(crate) async fn say(&self, audience: Uuid, entry: Entry) -> Result<()> {
        let owner = sqlx::query_scalar("select owner from audiences where id = $1");
        // Nobody can see it any more.
        let Some(owner) = owner.bind(audience).fetch_optional(&self.0.pool).await? else { return Ok(()) };
        self.0.journal.add(owner, entry);
        Ok(())
    }

    /// Deletes everything that only this account, or this circle, could see. What an account shared with others stays.
    /// Nothing brings the rest back, because the key it was sealed with is gone as well.
    pub async fn forget_owner(&self, owner: Uuid) -> Result<()> {
        self.forget_contacts_of(owner).await?;
        let uploads: Vec<(Uuid, String)> = sqlx::query_as("select id, name_there from uploads where user_id = $1")
            .bind(owner)
            .fetch_all(&self.0.pool)
            .await?;
        for (id, name) in uploads {
            self.0.store.cancel_upload(&name).await?;
            sqlx::query("delete from uploads where id = $1").bind(id).execute(&self.0.pool).await?;
        }
        for wish in [
            "delete from home_photos where user_id = $1",
            "delete from backgrounds where user_id = $1",
            "delete from never_on_home where user_id = $1",
        ] {
            sqlx::query(wish).bind(owner).execute(&self.0.pool).await?;
        }
        let audience: Option<Uuid> = sqlx::query_scalar("select id from audiences where owner = $1")
            .bind(owner)
            .fetch_optional(&self.0.pool)
            .await?;
        let Some(audience) = audience else { return Ok(()) };
        for all in [
            "delete from items where audience = $1",
            "delete from albums where audience = $1",
            "update blobs set keep_until = now() where audience = $1",
        ] {
            sqlx::query(all).bind(audience).execute(&self.0.pool).await?;
        }
        self.remove_unused_blobs().await?;
        // These two still say what was there. The rest that is known about an audience goes with it.
        let mut tx = self.0.pool.begin().await?;
        for rest in [
            "delete from gone where audience = $1",
            "delete from home_rows where audience = $1",
            "delete from audiences where id = $1",
        ] {
            sqlx::query(rest).bind(audience).execute(&mut *tx).await?;
        }
        Ok(tx.commit().await?)
    }

    pub(crate) async fn key(&self, audience: Uuid) -> Result<Key> {
        let wrapped: Vec<u8> = sqlx::query_scalar("select wrapped_key from audiences where id = $1")
            .bind(audience)
            .fetch_optional(&self.0.pool)
            .await?
            .ok_or(FilesError::NotFound)?;
        Ok(self.0.key.unwrap(&wrapped)?)
    }
}
