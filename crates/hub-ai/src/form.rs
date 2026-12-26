//! Has a model fill in a form, wherever the hub wants to understand something and nobody is talking with it: what a letter
//! asks for, what kind of mail something is, what a photo shows. Whoever calls this decides who is asked, what they get to
//! see and who pays. What is the same everywhere is here: finding the form in the answer, and asking again when something
//! is wrong with it.

use std::{collections::BTreeSet, sync::Arc};

use serde::de::DeserializeOwned;

use crate::{Message, Reply, Stop, ToolCall, ToolDefinition};

/// Small models sometimes answer in words first, or leave something out.
const TRIES: usize = 3;

/// Why there is no form.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unfilled {
    #[error("The AI declined to read this")]
    Refused,
    #[error("This is too long for the AI")]
    TooLong,
    /// What was wrong with the last one, in words for the model.
    #[error("The AI couldn't process this: {0}")]
    Wrong(String),
}

pub struct Filled<T, A> {
    pub form: Result<T, Unfilled>,
    /// All answers on the way there, which somebody pays for. There is at least one.
    pub answers: Vec<A>,
}

impl<T, A> Filled<T, A> {
    /// The answer with the form in it.
    pub fn last(&self) -> &A {
        self.answers.last().expect("there is at least one")
    }
}

/// `ask` gets the conversation so far. `check` says what is wrong with a form, in words for the model. After the last try,
/// a form that only `check` had something against counts all the same.
pub async fn fill_in<T: DeserializeOwned, A: AsRef<Reply>, E, F: Future<Output = Result<A, E>>>(
    form: &ToolDefinition,
    messages: Vec<Message>,
    mut ask: impl FnMut(Arc<Vec<Message>>) -> F,
    mut check: impl FnMut(&T) -> Option<String>,
) -> Result<Filled<T, A>, E> {
    let mut messages = Arc::new(messages);
    let name = &form.name;
    let (mut answers, mut read, mut why) = (Vec::new(), None, Unfilled::Refused);
    for _ in 0..TRIES {
        let answer = ask(messages.clone()).await?;
        let reply = answer.as_ref().clone();
        answers.push(answer);
        if let Stop::Refused | Stop::Length = reply.stop {
            why = if reply.stop == Stop::Refused { Unfilled::Refused } else { Unfilled::TooLong };
            break;
        }
        let call = reply.calls().find(|call| call.name == *name).cloned();
        let wrong = match &call {
            Some(call) => match serde_json::from_value::<T>(call.input.clone()) {
                Ok(form) => {
                    let wrong = check(&form);
                    read = Some(form);
                    wrong
                }
                Err(error) => Some(format!("The form is not right: {error}. Call {name} again with all of it.")),
            },
            None => Some(format!("Nothing was written down. Call {name}.")),
        };
        let Some(wrong) = wrong else { break };
        let results = reply.calls().map(|other| sent_back(other, call.as_ref(), &wrong)).collect::<Vec<_>>();
        let messages = Arc::make_mut(&mut messages);
        messages.push(Message::Assistant(reply));
        match results.is_empty() {
            true => messages.push(Message::user(wrong.clone())),
            false => messages.extend(results),
        }
        why = Unfilled::Wrong(wrong);
    }
    Ok(Filled { form: read.ok_or(why), answers })
}

/// What is wrong with a form that should say something about each of so many things, by their numbers from 1.
pub fn left_out(given: impl IntoIterator<Item = usize>, all: usize) -> Option<String> {
    let given: BTreeSet<usize> = given.into_iter().collect();
    let missing: Vec<_> = (1..=all).filter(|number| !given.contains(number)).map(|number| number.to_string()).collect();
    (!missing.is_empty())
        .then(|| format!("It leaves out number {}. Call it again with all of them.", missing.join(", ")))
}

/// Every call gets a result, because services refuse a conversation where one is missing.
fn sent_back(call: &ToolCall, form: Option<&ToolCall>, wrong: &str) -> Message {
    let is_the_form = form.is_none_or(|form| form.id == call.id);
    let output = if is_the_form { wrong.to_owned() } else { "Only one form is needed.".to_owned() };
    Message::Tool {
        call_id: call.id.clone(),
        name: call.name.clone(),
        output,
        is_error: true,
        pictures: Vec::new(),
        opens: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::future::ready;

    use futures::executor::block_on;
    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::*;
    use crate::{Part, Usage};

    #[derive(Debug, PartialEq, Deserialize)]
    struct Numbers {
        all: Vec<usize>,
    }

    fn says(parts: Vec<Part>, stop: Stop) -> Reply {
        Reply { parts, stop, usage: Usage::default(), original: None }
    }

    fn calls(inputs: &[(&str, Value)]) -> Reply {
        let call = |(at, (name, input)): (usize, &(&str, Value))| {
            Part::Call(ToolCall { id: at.to_string(), name: (*name).to_owned(), input: input.clone() })
        };
        says(inputs.iter().enumerate().map(call).collect(), Stop::Calls)
    }

    /// What came out, and what the model saw the last time.
    fn asked(replies: Vec<Reply>) -> (Filled<Numbers, Reply>, Vec<Message>) {
        let form =
            ToolDefinition { name: "note".into(), description: String::new(), input: json!({}), on_request: false };
        let (mut replies, mut seen) = (replies.into_iter(), Vec::new());
        let ask = |messages: Arc<Vec<Message>>| {
            seen = messages.to_vec();
            ready(replies.next().ok_or("asked too often"))
        };
        let check = |form: &Numbers| left_out(form.all.iter().copied(), 3);
        let filled = block_on(fill_in(&form, vec![Message::user("Which ones?")], ask, check)).unwrap();
        (filled, seen)
    }

    #[test]
    fn it_asks_again_until_the_form_is_right() {
        let words = says(vec![Part::Text { text: "One, two and three".into() }], Stop::Done);
        let unreadable = calls(&[("other", json!({})), ("note", json!({ "all": "1 to 3" }))]);
        let (filled, seen) = asked(vec![words, unreadable, calls(&[("note", json!({ "all": [1, 2, 3] }))])]);
        assert_eq!((filled.form, filled.answers.len()), (Ok(Numbers { all: vec![1, 2, 3] }), 3));
        assert_eq!(seen[2], Message::user("Nothing was written down. Call note."));
        // Every call has a result, also the one that nobody asked for.
        let [.., Message::Tool { call_id: other, .. }, Message::Tool { call_id, output, is_error: true, .. }] =
            &seen[..]
        else {
            panic!("{seen:?}")
        };
        assert!(
            (other.as_str(), call_id.as_str()) == ("0", "1") && output.contains("The form is not right"),
            "{output}"
        );
    }

    #[test]
    fn what_could_be_read_counts_in_the_end() {
        let part = || calls(&[("note", json!({ "all": [2] }))]);
        let (filled, seen) = asked(vec![part(), part(), part()]);
        assert_eq!(filled.form, Ok(Numbers { all: vec![2] }));
        assert!(
            matches!(seen.last(), Some(Message::Tool { output, .. }) if output.contains("number 1, 3.")),
            "{seen:?}"
        );

        let (filled, _) = asked(vec![says(Vec::new(), Stop::Refused)]);
        assert_eq!((filled.form, filled.answers.len()), (Err(Unfilled::Refused), 1));
    }
}
