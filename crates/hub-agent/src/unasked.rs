//! What the AI may do that nobody has asked for.
//!
//! People choose one of four levels, for everything and for each area or mailbox where they want another one
//! ([`AutonomySettings`]). The same words stand for the same everywhere.
//!
//! Code decides this and not the model. A tool that changes something only runs without being asked if it says in which
//! [`Area`] and if the hub can undo the call, see [`crate::backs`]. Everything else is something to suggest, see
//! [`crate::ideas`]. Below the highest level it also leaves what people entered as it is, so it
//! only adds things and fills in what is empty.
//!
//! The rules about private things stay the same. The AI of a person knows what only they may know, so without being asked
//! it changes nothing that others see. What everyone shares is up to the AI of the household, which knows nothing private.

use hub_protocol::{
    ai::{AiEvent, Area, Autonomy, AutonomySettings, ConversationKind},
    wiki::Topic,
};
use sqlx::types::Json;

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

    /// What counts, after the owner's limit.
    fn levels(&self) -> AutonomySettings {
        match self.works_for {
            WorksFor::Person { .. } => self.chosen_autonomy().at_most(self.hub.settings.household().most),
            WorksFor::Home => self.chosen_autonomy(),
            // In a chat it takes part in what people say, which is another matter. For a group, it keeps a wiki and does
            // nothing else.
            WorksFor::Chat(_) | WorksFor::Group(_) => {
                AutonomySettings { level: Autonomy::OnlyWhenAsked, ..AutonomySettings::default() }
            }
        }
    }

    /// The most that it does anywhere without being asked.
    pub fn autonomy(&self) -> Autonomy {
        self.levels().highest()
    }

    /// How much it does there, such as in one mailbox.
    pub fn autonomy_in(&self, topic: &Topic) -> Autonomy {
        self.levels().of(topic)
    }

    /// The most that it does in this area, such as in one of the mailboxes.
    pub fn autonomy_in_some(&self, area: Area) -> Autonomy {
        let (levels, all) = (self.levels(), area.topic());
        let parts = levels.areas.iter().filter(|(topic, _)| topic.part == all.part).map(|(_, level)| *level);
        parts.fold(levels.of(&all), Autonomy::max)
    }

    pub fn may_change(&self, area: Area) -> bool {
        self.autonomy_in_some(area).acts()
    }

    /// How often it looks for something to do. What comes in where it works freely, such as in a mailbox, is handled at
    /// once, so that is no reason to look around more.
    pub fn pace(&self) -> Autonomy {
        let mut levels = self.levels();
        let comes_in = |topic: &Topic| topic.part == Area::Mail.topic().part;
        levels.areas.iter_mut().filter(|(topic, _)| comes_in(topic)).for_each(|(_, level)| {
            *level = (*level).min(Autonomy::HelpsOut);
        });
        levels.highest()
    }

    pub async fn load_autonomy(&self) -> sqlx::Result<()> {
        let (level, Json(areas)) = sqlx::query_as::<_, (String, _)>("select autonomy, levels from settings")
            .fetch_one(&self.books.pool)
            .await?;
        let settings = AutonomySettings { level: from_word(&level).unwrap_or_default(), areas };
        *self.autonomy.write().unwrap_or_else(|e| e.into_inner()) = settings;
        Ok(())
    }

    pub async fn choose_autonomy(&self, settings: &AutonomySettings) -> sqlx::Result<()> {
        sqlx::query("update settings set autonomy = $1, levels = $2")
            .bind(word(settings.level))
            .bind(Json(&settings.areas))
            .execute(&self.books.pool)
            .await?;
        self.load_autonomy().await?;
        self.emit(AiEvent::IdeasChanged);
        self.levels_changed();
        Ok(())
    }

    /// Lets the parts of the hub know that do something at some levels, such as reading new mail.
    pub fn levels_changed(&self) {
        self.instructions_changed.notify_one();
        if let WorksFor::Person { user, .. } = self.works_for {
            (self.hub.on_levels)(user);
        }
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
    pub fn may_replace(&self, area: Area) -> bool {
        !self.is_unasked() || self.account.autonomy_in_some(area) >= Autonomy::WorksFreely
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
