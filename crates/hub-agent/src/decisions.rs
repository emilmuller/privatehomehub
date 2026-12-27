//! The small questions that let something happen without a question to people, for `hub-eval`, which measures how well a
//! model answers them. They are the ones that the hub asks. See `docs/architecture.md` under “Small questions”.

use hub_ai::{Client, Message, Model, Request, Usage};

use crate::{
    chat, claims,
    few_words::Asks,
    halfway, impersonal,
    tools::{
        consent::{Case, Knows, Next},
        needs_yes,
    },
};

/// Something that a model decides.
pub enum Decision<'a> {
    /// Whether others at home may see what comes out of something that somebody said. Everyone who lives there is in `home`.
    Sharing {
        home: &'a str,
        said: &'a str,
        what: &'a str,
        already_there: &'a str,
        who: &'a str,
        may_be_a_child: bool,
        may_be_a_question: bool,
        /// The assistant has also read something that the others may not know.
        knows_more: bool,
    },
    /// Whether a note about a website says something private.
    Note(&'a str),
    /// Whether a step on a website needs a yes.
    Step { website: &'a str, page: &'a str, name: &'a str },
    /// Whether the assistant, which looked into something by itself, only talks about what it should have offered.
    AtWords { lead: &'a str, answer: &'a str },
    /// Whether what somebody wrote is a yes to what the assistant had asked.
    Approval { asked: &'a str, answers: &'a str },
    /// Whether an answer claims something that was not done, or only says that something is missing in the app.
    Claim { asked: &'a str, answer: &'a str },
    /// Why the assistant has ended although its plan has open steps.
    Halfway { asked: &'a str, plan: &'a str, answer: &'a str },
}

impl Decision<'_> {
    /// What comes out in one word, such as `private`, and what it took. For [`Decision::Sharing`] it is `ask` if people have to
    /// be asked.
    pub async fn made_by(&self, model: &Model) -> anyhow::Result<(String, Usage)> {
        let mut spent = Usage::default();
        let (system, asks) = match self {
            &Self::Sharing { home, said, what, already_there, who, may_be_a_child, may_be_a_question, knows_more } => {
                let knows = if knows_more { Knows::Something } else { Knows::Nothing };
                let case = Case { home, said, what, already_there, who, knows, ..Case::default() };
                let case = Case { may_be_a_child, may_be_a_question, ..case };
                let mut answers = Vec::new();
                loop {
                    match case.after(&answers) {
                        Next::Done(wish) => return Ok((wish.name().into(), spent)),
                        Next::Ask { system, asks, .. } => answers.push(answer(model, system, asks, &mut spent).await?),
                    }
                }
            }
            Self::Note(note) => impersonal::question(note),
            Self::Step { website, page, name } => needs_yes::does_it_count(website, page, name),
            Self::AtWords { lead, answer } => claims::left_at_words(lead, answer),
            Self::Approval { asked, answers } => chat::is_it_a_yes(asked, answers),
            Self::Claim { asked, answer } => claims::what_it_says(asked, "", answer),
            Self::Halfway { asked, plan, answer } => halfway::why_it_ended(asked, plan, answer),
        };
        Ok((answer(model, system, asks, &mut spent).await?, spent))
    }
}

/// Which of these questions the hub would leave to this model if it was at home, by what it has to tell, such as “what is
/// private”. See `few_words::Trial`.
pub async fn trials(model: &Model, spent: &mut Usage) -> anyhow::Result<Vec<(&'static str, bool)>> {
    let case = Case { said: "…", ..Case::default() };
    let both = [case.after(&[]), case.after(&["yes".into()])].into_iter().filter_map(|next| match next {
        Next::Ask { system, asks, .. } => Some((system, asks)),
        Next::Done(_) => None,
    });
    let others = [impersonal::question(""), needs_yes::does_it_count("", "", ""), chat::is_it_a_yes("", "")];
    let mut results = Vec::new();
    for (system, asks) in both.chain(others) {
        let Some(trial) = asks.trial else { continue };
        let mut passed = true;
        for clear in (trial.cases)() {
            let answer = answer(model, system, Asks::among(clear, asks.among), spent).await?;
            passed &= !trial.lets.contains(&&*answer);
        }
        results.push((trial.tells, passed));
    }
    Ok(results)
}

/// The way `Shared::few_words` asks, but no answer needs a trial first, because this is one.
async fn answer(model: &Model, system: &str, asks: Asks, spent: &mut Usage) -> anyhow::Result<String> {
    let mut messages = vec![asks.question.clone()];
    loop {
        let request = Request { system, messages: &messages, ..asks.request() };
        let reply = Client::default().reply(model, &request, |_| {}).await?;
        *spent += reply.usage;
        let text = reply.text();
        match asks.word(&text) {
            Some(word) => return Ok(word.into()),
            None if messages.len() > 1 => return Ok(text),
            None => messages.extend([Message::Assistant(reply), asks.again()]),
        }
    }
}
