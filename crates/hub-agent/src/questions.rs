//! What the AI waits for: an answer, a yes, or a look at a change before it makes it. Each of these is a notice, next to
//! everything else that needs somebody, so that nobody has to look through their chats for it.
//!
//! What it suggests by itself is one already, see [`crate::ideas`].

use std::{
    collections::HashSet,
    sync::{Arc, Weak},
};

use hub_live::To;
use hub_notice::{Answer as Noticed, Asked, Lookout};
use hub_protocol::{
    ai::{Answer, Conversation, WaitsFor},
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use hub_words::shortened;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Agents, Inner,
    account::{Account, WorksFor},
    books::Books,
    ideas::account_of,
    tools::SUGGEST,
};

/// What each of them is called in the list, in front of its id.
pub(crate) const QUESTIONS: &str = "questions";

/// More choices than this, or longer ones, are easier to read in the chat.
const MOST_CHOICES: usize = 3;
const LONGEST_CHOICE: usize = 30;

/// Characters of what somebody has to know to answer.
const LONGEST: usize = 200;

#[derive(FromRow)]
struct Row {
    call: Uuid,
    conversation: Uuid,
    title: String,
    waits_for: Json<WaitsFor>,
}

/// What a press answers.
#[derive(Serialize, Deserialize)]
struct Chosen {
    call: Uuid,
    choice: String,
}

/// The first question of every conversation that waits for one, the oldest first.
async fn open(books: &Books) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(
        "select a.id as call, c.id as conversation, c.title, a.waits_for from conversations c
             join lateral (
                 select id, waits_for from calls
                 where conversation_id = c.id and state = 'waiting' and answer is null
                     and waits_for->>'device_id' is null and name <> $1
                 order by position, id limit 1
             ) a on true
         where c.state = 'waiting' and not c.archived order by a.id",
    )
    .bind(SUGGEST)
    .fetch_all(&books.pool)
    .await
}

fn notice(Row { call, conversation, title, waits_for: Json(waits_for) }: Row) -> Option<Notice> {
    // The hub tells a child what it waits for, and asks whoever decides.
    if !waits_for.decided_by().is_empty() {
        return None;
    }
    let mut question = waits_for.asks()?.into_owned();
    let chat = if title.is_empty() { "In a chat with your assistant".to_owned() } else { format!("In “{title}”") };
    let (text, presses) = match waits_for {
        WaitsFor::Question { details, choices, .. } => {
            let fit = choices.len() <= MOST_CHOICES && choices.iter().all(|one| one.chars().count() <= LONGEST_CHOICE);
            let press = |choice: String| {
                let chosen = Chosen { call, choice: choice.clone() };
                Press { label: choice, does: Does::Touch(serde_json::to_value(chosen).unwrap_or_default()) }
            };
            let presses = if fit { choices.into_iter().map(press).collect() } else { vec![] };
            (if details.is_empty() { chat } else { shortened(&details, LONGEST) }, presses)
        }
        WaitsFor::SignIn(sign_in) => {
            let why = std::mem::replace(&mut question, sign_in.question());
            let about = Some(&sign_in.about).filter(|about| !about.is_empty());
            (about.map_or(why.clone(), |about| format!("{}. {about}", why.trim_end_matches('.'))), vec![])
        }
        // Whoever says yes has to see to what, and that is in the chat.
        _ => (chat, vec![]),
    };
    Some(Notice {
        id: call.to_string(),
        kind: "question".into(),
        icon: "❓".into(),
        title: question,
        text,
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Chat, conversation)),
        opens: None,
        presses,
    })
}

struct Questions(Weak<Inner>);

pub(crate) fn add_to(agents: &Agents) {
    agents.notices().add(Questions(Arc::downgrade(&agents.0)));
}

impl Account {
    /// Tells the apps to look again when a conversation begins or stops to wait for the person.
    pub(crate) fn asks(&self, conversation: &Conversation) {
        let question = conversation.asks.clone().filter(|_| !conversation.archived);
        self.question_is(conversation.id, question);
    }

    pub(crate) fn question_is(&self, conversation: Uuid, question: Option<String>) {
        let WorksFor::Person { user, .. } = self.works_for else { return };
        // Nobody knows what was there before the hub started.
        if self.questions.lock().insert(conversation, question.clone()) != Some(question) {
            self.hub.notices.changed(To::User(user));
        }
    }
}

impl Lookout for Questions {
    fn id(&self) -> &'static str {
        QUESTIONS
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Noticed<'a, Vec<Notice>> {
        Box::pin(async {
            let Some(account) = account_of(&self.0, asked).await? else { return Ok(vec![]) };
            let open = open(&account.books).await.map_err(|error| error.to_string())?;
            // One sign-in is enough for everything that waits for it.
            let mut sites = HashSet::new();
            let is_first = |row: &Row| match &row.waits_for.0 {
                WaitsFor::SignIn(sign_in) => sign_in.site.is_empty() || sites.insert(sign_in.site.clone()),
                _ => true,
            };
            Ok(open.into_iter().filter(is_first).filter_map(notice).collect())
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Noticed<'a, Pressed> {
        Box::pin(async move {
            let gone = || "This question has already been answered".to_owned();
            let Chosen { call, choice } = Chosen::deserialize(with).map_err(|_| gone())?;
            let account = account_of(&self.0, asked).await?.ok_or_else(gone)?;
            let answer = serde_json::to_value(Answer::Text { text: choice }).map_err(|error| error.to_string())?;
            let answered = account.books.answer_call(call, &answer).await.map_err(|error| error.to_string())?;
            account.nudge(answered.ok_or_else(gone)?);
            Ok(Pressed::default())
        })
    }
}
