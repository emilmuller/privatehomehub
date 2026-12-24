//! What nobody knows yet. The keeper writes it down when it comes up, and whoever knows it answers it once.

use hub_protocol::wiki::WikiQuestion;
use jiff_sqlx::Timestamp as SqlTimestamp;
use uuid::Uuid;

use crate::{Result, Wiki, WikiError, page::Sight, refused};

const LONGEST: usize = 300;

/// More of them would be a chore, and nobody would answer any.
const MOST_OPEN: i64 = 20;

/// Something to find out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// In one sentence, such as “When does the warranty of the dishwasher end?”
    pub question: String,
    pub page: Option<Uuid>,
    /// What made it come up. When that is taken away, so is the question.
    pub source: Option<Uuid>,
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
        if open.len() as i64 >= MOST_OPEN {
            return Err(refused("There are too many open questions already. Find an answer to one of them first"));
        }
        let id = Uuid::now_v7();
        sqlx::query("insert into questions (id, question, page, source, private) values ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(question)
            .bind(ask.page)
            .bind(ask.source)
            .bind(ask.private)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.all.tell(self.audience);
        Ok(id)
    }

    /// The open ones, the last first.
    pub async fn questions(&self, sight: Sight) -> Result<Vec<WikiQuestion>> {
        let rows: Vec<(Uuid, String, Option<String>, SqlTimestamp)> = sqlx::query_as(
            "select q.id, q.question, p.name, q.asked_at from questions q
             left join pages p on p.id = q.page and p.gone_at is null
             where q.settled_at is null and ($1 or not q.private) order by q.id desc",
        )
        .bind(sight == Sight::All)
        .fetch_all(&self.pool)
        .await?;
        let of = self.of();
        let shown = |(id, question, page, at): (Uuid, String, Option<String>, SqlTimestamp)| WikiQuestion {
            of,
            id,
            question,
            page,
            at: at.to_jiff(),
        };
        Ok(rows.into_iter().map(shown).collect())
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
