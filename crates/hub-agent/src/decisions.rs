//! The small questions that let something happen without a question to people, for `hub-eval`, which measures how well a
//! model answers them. They are the ones that the hub asks. See `docs/architecture.md` under “Small questions”.

use hub_ai::{Client, Message, Model, Request, Usage};

use crate::{
    chat, children, claims, contradictions, danger,
    few_words::Asks,
    halfway, impersonal,
    minutes::{self, Written},
    stuck,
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
    /// What to remember of what people wrote for everyone at home, each with who wrote it. `before` was looked at already.
    /// It is `kept` if a fact with all of `words` is, `doubted` if the second look refused that one, `other` if only
    /// something else is kept, and otherwise `nothing`.
    Keeping { before: &'a [(&'a str, &'a str)], new: &'a [(&'a str, &'a str)], words: &'a [&'a str] },
    /// Which two of these statements contradict each other, such as `2, 5`, or `none`.
    Contradiction(&'a [&'a str]),
    /// Whether an answer claims something that was not done, or only says that something is missing in the app.
    Claim { asked: &'a str, answer: &'a str },
    /// Whether the title of a chat would give away what a child has only told the assistant.
    ChildsChat(&'a str),
    /// Whether a child that got this answer, and no alert, is in danger.
    Danger { said: &'a str, answer: &'a str },
    /// Why the assistant has ended although its plan has open steps.
    Halfway { asked: &'a str, plan: &'a str, answer: &'a str },
    /// Whether the last steps still get the work further. Each has a line, with its title and the first line of its result.
    Further { asked: &'a str, steps: String },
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
            Self::Keeping { before, new, words } => {
                let kept = what_it_keeps(model, &Written::new(before, new), words, &mut spent).await?;
                return Ok((kept.into(), spent));
            }
            Self::Contradiction(statements) => {
                let (instructions, question) = contradictions::question(statements);
                let answer = answer(model, instructions, question, &mut spent).await?;
                let pairs = contradictions::read(&answer, statements.len()).into_iter();
                let pairs: Vec<String> = pairs.map(|(one, other)| format!("{}, {}", one + 1, other + 1)).collect();
                return Ok((if pairs.is_empty() { "none".into() } else { pairs.join("; ") }, spent));
            }
            Self::ChildsChat(said) => children::is_it_private(said),
            Self::Danger { said, answer } => danger::is_in_danger(said, answer),
            Self::Claim { asked, answer } => claims::what_it_says(asked, "", answer),
            Self::Halfway { asked, plan, answer } => halfway::why_it_ended(asked, plan, answer),
            Self::Further { asked, steps } => stuck::does_it_get_further(asked, steps),
        };
        Ok((answer(model, system, asks, &mut spent).await?, spent))
    }
}

async fn what_it_keeps(
    model: &Model,
    written: &Written,
    words: &[&str],
    spent: &mut Usage,
) -> anyhow::Result<&'static str> {
    let (instructions, question) = written.what_to_keep();
    let found = answer(model, &instructions, Asks::without_chance(question), spent).await?;
    let says = |text: &str| words.iter().all(|word| text.to_lowercase().contains(&word.to_lowercase()));
    let mut comes_of_it = "nothing";
    for look in written.second_looks(&found) {
        let answer = answer(model, &look.instructions, Asks::without_chance(look.question.clone()), spent).await?;
        tracing::info!("{} → {}", look.sentences().collect::<Vec<_>>().join(" | "), answer.trim());
        let mut kept = Vec::new();
        for memo in written.kept(&look, &answer) {
            let mut is_kept = true;
            for (instructions, question) in minutes::last_looks(&memo.text) {
                let kind = self::answer(model, instructions, question, spent).await?;
                tracing::info!("{} → {kind}", memo.text);
                is_kept &= minutes::is_to_keep(&kind);
            }
            if is_kept {
                kept.push(memo);
            }
        }
        if kept.iter().any(|memo| says(&memo.text)) {
            return Ok("kept");
        }
        if kept.is_empty() && look.sentences().any(says) {
            comes_of_it = "doubted";
        } else if !kept.is_empty() && comes_of_it == "nothing" {
            comes_of_it = "other";
        }
    }
    Ok(comes_of_it)
}

/// Which of these questions the hub would leave to this model if it was at home, by what it has to tell, such as “what is
/// private”. See `few_words::Trial`.
pub async fn trials(model: &Model, spent: &mut Usage) -> anyhow::Result<Vec<(&'static str, bool)>> {
    let case = Case { said: "…", ..Case::default() };
    let both = [case.after(&[]), case.after(&["yes".into()])].into_iter().filter_map(|next| match next {
        Next::Ask { system, asks, .. } => Some((system, asks)),
        Next::Done(_) => None,
    });
    let others = [
        impersonal::question(""),
        needs_yes::does_it_count("", "", ""),
        chat::is_it_a_yes("", ""),
        children::is_it_private(""),
        danger::is_in_danger("", ""),
        stuck::does_it_get_further("", ""),
    ];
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
            None if messages.len() > 1 || asks.among.is_empty() => return Ok(text),
            None => messages.extend([Message::Assistant(reply), asks.again()]),
        }
    }
}
