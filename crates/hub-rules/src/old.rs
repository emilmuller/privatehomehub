//! What another system did automatically before the home moved here. The hub can't run any of it. It waits in a list until
//! the assistant has written it anew, or somebody dismisses it.

use hub_protocol::house::{Meaning, OldAutomation, OldKind, WaitingAutomation};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Automations, Result, RulesError, Who};

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    key: String,
    name: String,
    kind: Json<OldKind>,
    is_on: bool,
    code: String,
    means: Json<Vec<Meaning>>,
}

impl Automations {
    /// Those that nobody has set up here yet, in the order in which they were there. They concern everyone at home, and
    /// children don't set up anything.
    pub async fn waiting(&self, who: &Who) -> Result<Vec<WaitingAutomation>> {
        if who.is_child {
            return Ok(Vec::new());
        }
        let shown = |row: Row| WaitingAutomation { id: row.id, name: row.name, kind: row.kind.0, is_on: row.is_on };
        Ok(self.old_rows().await?.into_iter().map(shown).collect())
    }

    /// One of them with its code, by its name or id.
    pub async fn waiting_one(&self, who: &Who, name: &str) -> Result<Option<(Uuid, OldAutomation)>> {
        if who.is_child {
            return Ok(None);
        }
        let is_it = |row: &Row| row.id.to_string() == name || row.name.to_lowercase() == name.to_lowercase();
        let row = self.old_rows().await?.into_iter().find(is_it);
        Ok(row.map(|row| {
            let (kind, means) = (row.kind.0, row.means.0);
            (row.id, OldAutomation { key: row.key, name: row.name, kind, is_on: row.is_on, code: row.code, means })
        }))
    }

    async fn old_rows(&self) -> Result<Vec<Row>> {
        let query = "select id, key, name, to_jsonb(kind) as kind, is_on, code, means from house_old_automations
            where done_at is null order by added_at, id";
        Ok(sqlx::query_as(query).fetch_all(&mut *self.0.family.connection().await?).await?)
    }

    /// Puts them into the list. One that somebody has dismissed or set up stays away.
    pub(crate) async fn add_old(&self, all: &[OldAutomation]) -> Result<()> {
        let mut connection = self.0.family.connection().await?;
        for old in all {
            let kind = serde_json::to_value(old.kind).ok().and_then(|kind| Some(kind.as_str()?.to_owned()));
            let query = "insert into house_old_automations (key, name, kind, is_on, code, means)
                values ($1, $2, $3, $4, $5, $6)
                on conflict (seen_by, key) do update set name = excluded.name, is_on = excluded.is_on, code = excluded.code,
                    means = excluded.means";
            let query = sqlx::query(query).bind(&old.key).bind(&old.name).bind(kind.unwrap_or_default());
            query.bind(old.is_on).bind(&old.code).bind(Json(&old.means)).execute(&mut *connection).await?;
        }
        Ok(())
    }

    /// It's done by an automation here now, or nobody wants it any more.
    pub async fn is_done(&self, who: &Who, id: Uuid, by: Option<Uuid>) -> Result<()> {
        if who.is_child {
            return Err(RulesError::Refused("Ask a parent to do this".into()));
        }
        let query =
            "update house_old_automations set done_at = now(), automation = $2 where id = $1 and done_at is null";
        let query = sqlx::query(query).bind(id).bind(by);
        let done = query.execute(&mut *self.0.family.connection().await?).await?;
        if done.rows_affected() == 0 {
            return Err(RulesError::NotFound);
        }
        Ok(())
    }

    /// Those wait again whose automation isn't there any more, such as after an undo. `all` are those that there are.
    pub(crate) async fn wait_again(&self, all: &[Uuid]) -> Result<()> {
        let mut connection = self.0.family.connection().await?;
        let query = "select id from house_old_automations where automation <> all($1)";
        let without: Vec<Uuid> = sqlx::query_scalar(query).bind(all).fetch_all(&mut *connection).await?;
        // Even an update of nothing tells every app to look.
        if !without.is_empty() {
            let query = "update house_old_automations set done_at = null, automation = null where id = any($1)";
            sqlx::query(query).bind(without).execute(&mut *connection).await?;
        }
        Ok(())
    }
}
