//! Small questions that a model answers with a few words, such as whether to speak in a chat. How to ask them is in
//! `docs/architecture.md` under “Small questions”.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use hub_ai::{Message, Model, Reply, Request, Stop};
use parking_lot::Mutex;
use tokio::sync::OnceCell;

use crate::{AskError, Shared, journal::Occasion, standins::Candidate};

/// What a model is asked.
pub(crate) struct Asks {
    pub question: Message,
    /// The only words that are an answer. Any will do if there are none.
    pub among: &'static [&'static str],
    /// A model at home always answers the same question in the same way.
    pub without_chance: bool,
    pub trial: Option<&'static Trial>,
}

/// Some answers let something happen that nobody is asked about, such as sharing what someone said. Very small models say
/// yes to almost anything. So before such an answer of a model at home counts, it has to get a few clear cases right.
pub(crate) struct Trial {
    /// What it has to tell, as in “Tested if “granite” can tell what someone wants to share”.
    pub tells: &'static str,
    /// The answers that let something happen. In each of the cases, all of them are wrong.
    pub lets: &'static [&'static str],
    pub cases: fn() -> Vec<String>,
    /// What counts instead of such an answer if the model gets a case wrong.
    pub otherwise: &'static str,
}

/// Which models passed which trial, until the hub starts again.
#[derive(Default)]
pub(crate) struct Trials(Mutex<HashMap<Tried, Arc<OnceCell<bool>>>>);

#[derive(PartialEq, Eq, Hash)]
struct Tried {
    address: Option<String>,
    model: String,
    tells: &'static str,
}

impl Asks {
    pub fn among(question: String, among: &'static [&'static str]) -> Self {
        Self { among, ..Self::without_chance(question) }
    }

    pub fn without_chance(question: String) -> Self {
        Self { without_chance: true, ..Message::user(question).into() }
    }

    pub fn yes_or_no(question: String) -> Self {
        Self::among(question, &["yes", "no"])
    }

    pub fn after(self, trial: &'static Trial) -> Self {
        Self { trial: Some(trial), ..self }
    }

    /// How all of them are asked. A model at home answers at once instead of thinking for minutes.
    pub fn request<'a>(&self) -> Request<'a> {
        let without_chance = self.without_chance;
        Request { max_output: Some(6000), without_thinking: true, without_chance, ..Request::default() }
    }

    /// Which of the words an answer is.
    pub fn word(&self, answer: &str) -> Option<&'static str> {
        the_word(answer, self.among)
    }

    /// For a model that has made up its mind and only not said it in the way that it should.
    pub fn again(&self) -> Message {
        Message::user(format!("Say that with one of these words and nothing else: {}", self.among.join(", ")))
    }
}

impl From<Message> for Asks {
    fn from(question: Message) -> Self {
        Self { question, among: &[], without_chance: false, trial: None }
    }
}

impl From<String> for Asks {
    fn from(question: String) -> Self {
        Message::user(question).into()
    }
}

/// What the small question is about, and where people can read about it.
#[derive(Clone, Copy)]
struct About<'a> {
    job: &'static str,
    occasion: &'a Occasion,
    system: &'a str,
}

impl Trials {
    /// What this model has got wrong, by what it had to tell.
    fn failed(&self, model: &Model) -> Vec<String> {
        let is_it = |tried: &Tried| tried.model == model.name && tried.address == model.endpoint.base_url;
        let trials = self.0.lock();
        let failed = trials.iter().filter(|(tried, passed)| is_it(tried) && passed.get() == Some(&false));
        let mut tells: Vec<_> = failed.map(|(tried, _)| tried.tells.to_owned()).collect();
        tells.sort_unstable();
        tells
    }
}

impl Shared {
    /// What these models are too small for, by the name that people see. Only what has been tried since the hub started.
    pub(crate) fn too_small_for(&self, models: &[Candidate]) -> BTreeMap<String, Vec<String>> {
        let failed = models.iter().map(|one| (one.choice.name.clone(), self.trials.failed(&one.model)));
        failed.filter(|(_, tells)| !tells.is_empty()).collect()
    }

    /// One short answer. Small models decide worse if they
    /// have to give a reason first. An answer that finds no end is none, and that must never pass for “no” or for “nothing”.
    pub(crate) async fn few_words(
        &self,
        line: &[Candidate],
        job: &'static str,
        occasion: &Occasion,
        system: &str,
        asks: impl Into<Asks>,
    ) -> Result<String, AskError> {
        let asks = asks.into();
        let about = About { job, occasion, system };
        let (answer, who) = self.one_answer(line, about, &asks).await?;
        match asks.trial {
            Some(trial) if trial.lets.contains(&&*answer) && !self.passes(&who, about, asks.among, trial).await? => {
                Ok(trial.otherwise.into())
            }
            _ => Ok(answer),
        }
    }

    /// Also says who answered.
    async fn one_answer(
        &self,
        line: &[Candidate],
        about: About<'_>,
        asks: &Asks,
    ) -> Result<(String, Candidate), AskError> {
        let (reply, who) = self.one_reply(line, about, asks, std::slice::from_ref(&asks.question)).await?;
        let answer = reply.text().trim().to_owned();
        if asks.among.is_empty() {
            return Ok((answer, who));
        }
        if let Some(word) = asks.word(&answer) {
            return Ok((word.into(), who));
        }
        let messages = [asks.question.clone(), Message::Assistant(reply), asks.again()];
        let (reply, who) = self.one_reply(line, about, asks, &messages).await?;
        let answer = reply.text();
        Ok((asks.word(&answer).map_or(answer, str::to_owned), who))
    }

    async fn one_reply(
        &self,
        line: &[Candidate],
        About { job, occasion, system }: About<'_>,
        asks: &Asks,
        messages: &[Message],
    ) -> Result<(Reply, Candidate), AskError> {
        let request = Request { system, messages, job, ..asks.request() };
        let (who, reply, _) = self.reply_in_turn(line, occasion, &request).await?;
        if reply.stop == Stop::Length {
            tracing::warn!(model = who.model.name, job, "The answer was cut off, because the model wrote too much");
            return Err(AskError::CutOff);
        }
        Ok((reply, who))
    }

    async fn passes(
        &self,
        who: &Candidate,
        about: About<'_>,
        among: &'static [&'static str],
        trial: &'static Trial,
    ) -> Result<bool, AskError> {
        let model = &who.model;
        if !model.is_at_home() {
            return Ok(true);
        }
        let tried = Tried { address: model.endpoint.base_url.clone(), model: model.name.clone(), tells: trial.tells };
        let passed = self.trials.0.lock().entry(tried).or_default().clone();
        let passes = passed.get_or_try_init(async || {
            let name = &who.choice.name;
            let title = format!("Tested if “{name}” can tell {}", trial.tells);
            let occasion = about
                .occasion
                .beside(format!("trial:{name}:{}", trial.tells), title)
                .because("Models at home can be too small for this");
            let about = About { occasion: &occasion, ..about };
            for case in (trial.cases)() {
                let asks = Asks::among(case, among);
                let (answer, _) = self.one_answer(std::slice::from_ref(who), about, &asks).await?;
                if trial.lets.contains(&&*answer) {
                    tracing::warn!(model = model.name, job = about.job, "A model at home is too small to decide this");
                    let problem = "It got a clear example wrong, so its answers to this question don't count";
                    self.note_problem(&occasion, problem.into()).await;
                    return Ok(false);
                }
            }
            Ok::<_, AskError>(true)
        });
        passes.await.copied()
    }
}

/// Which of these an answer is. Some say more before or after it, on another line.
fn the_word(answer: &str, among: &[&'static str]) -> Option<&'static str> {
    let is_it = |line: &str| {
        let word = line.trim_matches(|sign: char| !sign.is_alphabetic());
        among.iter().copied().find(|one| one.eq_ignore_ascii_case(word))
    };
    let mut lines = answer.lines().filter(|line| line.contains(char::is_alphabetic));
    let first = lines.next()?;
    lines.next_back().and_then(is_it).or_else(|| is_it(first))
}

#[cfg(test)]
mod tests {
    use super::the_word;

    #[test]
    fn one_word_is_found_in_an_answer() {
        for (answer, word) in [
            ("did", Some("did")),
            ("**Did.**", Some("did")),
            ("<answer>\nOther\n</answer>\n\nother", Some("other")),
            ("Other\n\nThe answer only explains something.", Some("other")),
            ("The assistant did it.", None),
            ("", None),
        ] {
            assert_eq!(the_word(answer, &["did", "cannot", "other"]), word, "{answer}");
        }
    }
}
