//! What nobody knows yet. The keeper writes it down when it comes up, and whoever knows it answers it once.
//!
//! Some questions only need a yes: whether the assistant should do something from now on that somebody has shown it again and
//! again. Nothing is an instruction before a person says so.

use hub_protocol::wiki::{Instruction, WikiQuestion, WikiSuggestion};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Person, Result, Wiki, WikiError, page::Sight, refused};

const LONGEST: usize = 300;

/// More of them would be a chore, and nobody would answer any.
const MOST_OPEN: i64 = 20;

/// Something to find out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// In one sentence, such as “When does the warranty of the dishwasher end?”
    pub question: String,
    pub page: Option<Uuid>,
    /// What made it come up. When that is taken away, so is the question.
    pub source: Option<Uuid>,
    /// What a yes would tell the AI. It is asked once and never again, whatever they say.
    pub instruction: Option<WikiSuggestion>,
    pub private: bool,
}

impl Wiki {
    pub async fn ask(&self, ask: &Ask) -> Result<Uuid> {
        let question = ask.question.split_whitespace().collect::<Vec<_>>().join(" ");
        if question.is_empty() || question.len() > LONGEST {
            return Err(refused("A question is one sentence"));
        }
        let mut tx = self.pool.begin().await?;
        // One after the other, so that two do not ask the same.
        sqlx::query("select from this_wiki for update").execute(&mut *tx).await?;
        let open: Vec<(Uuid, String)> =
            sqlx::query_as("select id, question from questions where settled_at is null").fetch_all(&mut *tx).await?;
        if let Some((known, _)) = open.iter().find(|(_, other)| other.to_lowercase() == question.to_lowercase()) {
            return Ok(*known);
        }
        let instruction = ask.instruction.as_ref().map(Json);
        let known: Option<Uuid> = sqlx::query_scalar("select id from questions where instruction = $1 limit 1")
            .bind(&instruction)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(known) = known {
            return Ok(known);
        }
        if open.len() as i64 >= MOST_OPEN {
            return Err(refused("There are too many open questions already. Find an answer to one of them first"));
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into questions (id, question, page, source, private, instruction) values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(question)
        .bind(ask.page)
        .bind(ask.source)
        .bind(ask.private)
        .bind(&instruction)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.all.tell(self.audience);
        Ok(id)
    }

    /// The open ones, the last first.
    pub async fn questions(&self, sight: Sight) -> Result<Vec<WikiQuestion>> {
        type Row = (Uuid, String, Option<String>, Option<Json<WikiSuggestion>>, SqlTimestamp);
        let rows: Vec<Row> = sqlx::query_as(
            "select q.id, q.question, p.name, q.instruction, q.asked_at from questions q
             left join pages p on p.id = q.page and p.gone_at is null
             where q.settled_at is null and ($1 or not q.private) order by q.id desc",
        )
        .bind(sight == Sight::All)
        .fetch_all(&self.pool)
        .await?;
        let of = self.of();
        let shown = |(id, question, page, instruction, at): Row| WikiQuestion {
            of,
            id,
            question,
            page,
            instruction: instruction.map(|Json(instruction)| instruction),
            at: at.to_jiff(),
        };
        Ok(rows.into_iter().map(shown).collect())
    }

    /// Somebody says yes to an instruction that was suggested. From now on it is theirs.
    pub async fn accept(&self, who: &Person, question: Uuid) -> Result<Instruction> {
        let query =
            "select instruction from questions where id = $1 and settled_at is null and instruction is not null";
        let wanted: Option<Json<WikiSuggestion>> =
            sqlx::query_scalar(query).bind(question).fetch_optional(&self.pool).await?;
        let Json(WikiSuggestion { applies_to, text }) = wanted.ok_or(WikiError::NotFound)?;
        let instruction = self.instruct(who, &applies_to, &text).await?;
        self.settle_question(question).await?;
        Ok(instruction)
    }

    /// The question does not have to be asked any more, because somebody answered it or nobody cares.
    pub async fn settle_question(&self, question: Uuid) -> Result<()> {
        let done = sqlx::query("update questions set settled_at = now() where id = $1 and settled_at is null")
            .bind(question)
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 0 {
            return Err(WikiError::NotFound);
        }
        self.all.tell(self.audience);
        Ok(())
    }
}
