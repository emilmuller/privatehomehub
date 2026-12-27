//! Memos that somebody deleted, for as long as they can restore them.
//!
//! Such a memo stays in its wiki, and so does every line that rests on it. Both are hidden, just like what rests on a file
//! in the trash, so restoring has nothing to put together again. What only it says in the tables of the home is deleted
//! there, as a part of the same change in Activity, which also brings it back. After [`trash::KEPT`] days, all of it goes
//! for good.

use futures::future::BoxFuture;
use hub_changes::{Trash, Viewer, who_deletes, who_deletes_for};
use hub_home::Asking;
use hub_index::Audience;
use hub_postgres::trash::{self, By, Thrown, Unwanted};
use hub_protocol::{self as protocol, wiki::WikiMemo};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    Result, Wiki, WikiError, Wikis,
    finds::{MEMOS, PAGES, with_private_parts},
    page::{SOURCE, Source},
    share::from_most,
};

/// What there is to know for restoring one.
#[derive(Serialize, Deserialize)]
struct About {
    /// The accounts, circles and chats in whose wiki it was. Nobody for that of the family.
    whose: Vec<Option<Uuid>>,
}

fn whose(audience: Audience) -> Option<Uuid> {
    if let Audience::Own(whose) = audience { Some(whose) } else { None }
}

fn audience(whose: Option<Uuid>) -> Audience {
    whose.map_or(Audience::Home, Audience::Own)
}

impl Wikis {
    /// What somebody can see of the memos that were kept from a chat or a conversation, the first of them first.
    pub async fn memos_of_talk(&self, who: Asking, talk: Uuid) -> Result<Vec<WikiMemo>> {
        let query = format!(
            "select {SOURCE} from sources where kind = 'memo' and talk = $1 and deleted_at is null order by id"
        );
        let mut all = Vec::new();
        for wiki in self.all_there(who.user, who.person).await? {
            let memos = sqlx::query_as(sqlx::AssertSqlSafe(query.clone())).bind(talk).fetch_all(&wiki.pool).await?;
            all.extend(wiki.with_pages(memos).await?);
        }
        all.sort_by_key(|memo| (memo.id, from_most(memo.of)));
        all.dedup_by(|other, first| {
            let is_same = other.id == first.id;
            if is_same {
                first.pages.append(&mut other.pages);
            }
            is_same
        });
        Ok(all)
    }

    /// Deletes everything that was kept from a chat or a conversation, wherever it is kept.
    pub async fn delete_talk(&self, who: Asking, talk: Uuid) -> Result<()> {
        for kept in self.kept_from(talk).await? {
            self.delete_everywhere(who, kept.memo).await?;
        }
        Ok(())
    }

    /// Deletes what somebody has said themselves, wherever it is kept. What others have said only goes from this one wiki,
    /// and whoever reads that sees in Activity who did it.
    pub async fn delete_here(&self, who: Asking, wiki: &Wiki, memo: Uuid) -> Result<()> {
        let known = wiki.memo_rows(Some(&[memo])).await?.pop().ok_or(WikiError::NotFound)?;
        if !wiki.is_shared || known.said_by == Some(who.user) {
            return self.delete_everywhere(who, memo).await;
        }
        let by = who_deletes_for(who.person, wiki.of());
        self.throw_away(who, &known, wiki, by, vec![whose(wiki.audience)]).await
    }

    /// Deletes a memo wherever it is kept. Only whoever does that hears of it, because people may take back what they said.
    pub async fn delete_everywhere(&self, who: Asking, memo: Uuid) -> Result<()> {
        let query = "select distinct whose from kept where memo = $1 and deleted_at is null";
        let places: Vec<Option<Uuid>> = sqlx::query_scalar(query).bind(memo).fetch_all(&self.0.home).await?;
        let mut known = None;
        for place in &places {
            if let Some(wiki) = self.if_there(audience(*place)).await? {
                known = known.or(wiki.memo_rows(Some(&[memo])).await?.pop());
            }
        }
        let known = known.ok_or(WikiError::NotFound)?;
        let own = self.of(protocol::Audience::Private, who.user, who.person).await?;
        self.throw_away(who, &known, &own, who_deletes(who.person), places).await
    }

    /// `trash` is the wiki of those who see that it was deleted.
    async fn throw_away(
        &self,
        who: Asking,
        memo: &Source,
        trash: &Wiki,
        by: By,
        places: Vec<Option<Uuid>>,
    ) -> Result<()> {
        // First what restores it, so that nothing is ever hidden without anybody being able to do that.
        let about = serde_json::json!(About { whose: places.clone() });
        let line = Unwanted { table: None, id: memo.id, kind: "memo", name: &memo.text, about: &about };
        let mut tx = trash.pool.begin().await?;
        trash::throw_away(&mut tx, by, line).await?;
        tx.commit().await?;
        for place in places {
            let Some(wiki) = self.if_there(audience(place)).await? else { continue };
            let is_theirs =
                place.is_none_or(|id| id == who.user || self.0.circles.for_person(id, who.person).is_some());
            // Undoing a change brings back rows only in the databases that whoever does that can open. In others, what
            // rests on it goes when nobody can restore it any more.
            if wiki.set_deleted(memo.id, true).await? && is_theirs {
                wiki.delete_in_tables(memo.id).await?;
            }
        }
        Ok(())
    }

    async fn restore_memo(&self, who: Asking, thing: Thrown) -> anyhow::Result<bool> {
        let About { whose } = serde_json::from_value(thing.about.0)?;
        let mut is_back = false;
        for place in whose {
            if let Some(wiki) = self.if_there(audience(place)).await? {
                is_back |= wiki.set_deleted(thing.id, false).await?;
            }
        }
        if is_back {
            let seen_by = match thing.seen_by {
                None => Some(who.user),
                Some(all) => Some(all).filter(|all| !all.is_nil()),
            };
            let trash = self.if_there(audience(seen_by)).await?.ok_or(WikiError::NotFound)?;
            let mut tx = trash.pool.begin().await?;
            trash::restore(&mut tx, thing.id, who.person).await?;
            tx.commit().await?;
        }
        Ok(is_back)
    }

    async fn delete_again(&self, who: Asking, thing: Thrown) -> Result<()> {
        let Some(all) = thing.seen_by else { return self.delete_everywhere(who, thing.id).await };
        let wiki = self.if_there(audience(Some(all).filter(|all| !all.is_nil()))).await?;
        self.delete_here(who, &wiki.ok_or(WikiError::NotFound)?, thing.id).await
    }
}

impl Trash for Wikis {
    fn databases(&self, viewer: Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>> {
        Box::pin(async move {
            let all = self.all_there(viewer.user, viewer.person).await?;
            Ok(all.into_iter().map(|wiki| wiki.pool).collect())
        })
    }

    fn restore(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(self.restore_memo(Asking { user: viewer.user, person: viewer.person }, thing))
    }

    fn delete(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            match self.delete_again(Asking { user: viewer.user, person: viewer.person }, thing).await {
                Ok(()) => Ok(true),
                Err(WikiError::NotFound) => Ok(false),
                Err(error) => Err(error.into()),
            }
        })
    }
}

impl Wiki {
    /// Hides a memo with every line that rests on it, or shows them again. False if there is nothing to do.
    async fn set_deleted(&self, memo: Uuid, is_deleted: bool) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let query = "update sources set deleted_at = case when $2 then now() end
                     where id = $1 and kind = 'memo' and (deleted_at is null) = $2";
        if sqlx::query(query).bind(memo).bind(is_deleted).execute(&mut *tx).await?.rows_affected() == 0 {
            return Ok(false);
        }
        if is_deleted {
            // What else those lines rested on may still say something.
            sqlx::query(
                "update sources set worked_in_at = null where id in (
                     select other.source from line_sources s join line_sources other on other.line = s.line
                     where s.source = $1 and other.source <> $1)",
            )
            .bind(memo)
            .execute(&mut *tx)
            .await?;
        }
        let pages = "select distinct l.page from lines l join line_sources s on s.line = l.id where s.source = $1";
        let pages: Vec<Uuid> = sqlx::query_scalar(pages).bind(memo).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let query = "update kept set deleted_at = case when $3 then now() end
                     where memo = $1 and whose is not distinct from $2 returning talk";
        let talks: Vec<Option<Uuid>> = sqlx::query_scalar(query)
            .bind(memo)
            .bind(whose(self.audience))
            .bind(is_deleted)
            .fetch_all(&self.all.0.home)
            .await?;
        self.all.changed(self.audience, MEMOS, [memo]);
        self.all.changed(self.audience, PAGES, with_private_parts(&pages));
        self.all.tell_talks(talks);
        Ok(true)
    }

    /// Ends the time in which somebody could restore something.
    pub(crate) async fn forget_what_was_deleted(&self) -> Result<()> {
        let query = "select id from sources where deleted_at < now() - make_interval(days => $1)";
        let gone: Vec<Uuid> = sqlx::query_scalar(query).bind(trash::KEPT).fetch_all(&self.pool).await?;
        for memo in gone {
            self.forget(memo).await?;
        }
        trash::forget(&self.pool).await?;
        Ok(())
    }
}
