//! What the AI may do that nobody has asked for.
//!
//! Code decides this and not the model. A tool that changes something only runs without being asked if it says in which
//! [`Area`] and if the hub can undo the call, see [`crate::backs`]. Everything else is something to suggest, see
//! [`crate::ideas`]. Below the highest level it also leaves what people entered as it is, so it
//! only adds things and fills in what is empty.
//!
//! The rules about private things stay the same. The AI of a person knows what only they may know, so without being asked
//! it changes nothing that others see. What everyone shares is up to the AI of the household, which knows nothing private.

use hub_protocol::ai::{Area, Autonomy, AutonomySettings, ConversationKind};

use crate::{
    account::{Account, WorksFor},
    books::{from_word, word},
    tools::Work,
};

impl Account {
    /// What this account has chosen, before the owner's limit.
    pub fn chosen_autonomy(&self) -> AutonomySettings {
        match self.works_for {
            WorksFor::Home => self.hub.settings.household().shared,
            _ => self.autonomy.read().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// How much it does that nobody has asked for.
    pub fn autonomy(&self) -> Autonomy {
        match self.works_for {
            WorksFor::Person { .. } => self.chosen_autonomy().level.min(self.hub.settings.household().most),
            WorksFor::Home => self.chosen_autonomy().level,
            // In a chat it takes part in what people say, which is another matter.
            WorksFor::Chat(_) => Autonomy::OnlyWhenAsked,
            // It keeps a wiki and does nothing else.
            WorksFor::Group(_) => Autonomy::OnlyWhenAsked,
        }
    }

    pub fn may_change(&self, area: Area) -> bool {
        self.autonomy() >= Autonomy::HelpsOut && !self.chosen_autonomy().asks.contains(&area)
    }

    pub async fn load_autonomy(&self) -> sqlx::Result<()> {
        let (level, asks): (String, Vec<String>) =
            sqlx::query_as("select autonomy, asks_first from settings").fetch_one(&self.books.pool).await?;
        let settings = AutonomySettings {
            level: from_word(&level).unwrap_or_default(),
            asks: asks.iter().filter_map(|area| from_word(area)).collect(),
        };
        *self.autonomy.write().unwrap_or_else(|e| e.into_inner()) = settings;
        Ok(())
    }

    pub async fn choose_autonomy(&self, settings: &AutonomySettings) -> sqlx::Result<()> {
        sqlx::query("update settings set autonomy = $1, asks_first = $2")
            .bind(word(settings.level))
            .bind(settings.asks.iter().map(word).collect::<Vec<_>>())
            .execute(&self.books.pool)
            .await?;
        self.load_autonomy().await
    }
}

impl Work {
    /// Whether nobody has asked for this.
    pub fn is_unasked(&self) -> bool {
        self.talk.shown.kind == ConversationKind::Idea
    }

    /// Whether nobody sees what is done here, so that it is written down and can be undone: what nobody has asked for,
    /// what they only said yes to, and what a task does.
    pub fn is_recorded(&self) -> bool {
        matches!(self.talk.shown.kind, ConversationKind::Idea | ConversationKind::Task) || self.talk.for_task.is_some()
    }

    /// Whether this may change what people entered themselves. Otherwise it only adds things and fills in what is empty.
    pub fn may_replace(&self) -> bool {
        !self.is_unasked() || self.account.autonomy() >= Autonomy::WorksFreely
    }

    /// Writes down what it changed, for people.
    pub async fn did(&self, what: &str) -> sqlx::Result<()> {
        let query = match self.is_unasked() {
            true => "update ideas set did = array_append(did, $2) where conversation_id = $1",
            // What a helper did belongs to what it helped with.
            false => {
                "update conversations set did = array_append(did, $2) where cardinality(did) < 50
                     and id = (select case kind when 'helper' then parent_id else id end from conversations where id = $1)"
            }
        };
        sqlx::query(query).bind(self.talk.shown.id).bind(what).execute(&self.account.books.pool).await?;
        Ok(())
    }
}
