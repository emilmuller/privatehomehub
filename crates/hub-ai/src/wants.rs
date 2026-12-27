//! What a service wants although most others do without it. Nobody says so beforehand, so it is found out when it refuses a
//! request, and known from then on.

use futures::stream::BoxStream;
use serde_json::Value;

use crate::{Effort, Error, Model, Result, http::Http};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wants {
    /// The person and the model take turns, the ids of calls are short, and there is nothing that is not in the standard.
    /// That is how Mistral and the templates of many models at home want it.
    pub order: bool,
    /// Something to read as the thoughts behind every answer, also where another model gave it. DeepSeek and Kimi want that.
    pub thoughts: bool,
    pub efforts: Efforts,
    /// The newer name for the longest answer, which OpenAI's own models insist on.
    pub completion_limit: bool,
    /// To choose itself how much it leaves to chance.
    pub chance: bool,
}

/// Which efforts a model knows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Efforts {
    #[default]
    All,
    /// Some only think a little or a lot, and few know more than a lot.
    LowAndHigh,
    /// It always thinks in the same way, or not at all.
    None,
}

impl Wants {
    /// How to say how hard the model should think.
    pub fn effort(self, model: &Model) -> Option<&'static str> {
        match (self.efforts, model.effort) {
            (Efforts::All, effort) => Some(effort.name()),
            (Efforts::LowAndHigh, Effort::Low) => Some(Effort::Low.name()),
            (Efforts::LowAndHigh, _) => Some(Effort::High.name()),
            (Efforts::None, _) => None,
        }
    }

    /// What to try after this error, if anything.
    fn after(self, error: &Error) -> Option<Self> {
        let said = error.said().to_lowercase();
        let is_about = |words: &[&str]| words.iter().any(|word| said.contains(word));
        match error {
            // Whoever has sent the pictures can leave them out.
            Error::Rejected(_) if is_about(&["image", "picture", "vision"]) => return None,
            Error::Rejected(_) => {}
            // llama.cpp calls it a mistake of its own when a template refuses something.
            Error::Unavailable { .. } if is_about(&["role", "template", "jinja"]) => {}
            _ => return None,
        }
        let thoughts = (!self.thoughts).then_some(Self { thoughts: true, ..self });
        let order = (!self.order).then_some(Self { order: true, ..self });
        let efforts = match self.efforts {
            Efforts::All => Some(Self { efforts: Efforts::LowAndHigh, ..self }),
            Efforts::LowAndHigh => Some(Self { efforts: Efforts::None, ..self }),
            Efforts::None => None,
        };
        match () {
            () if !self.completion_limit && is_about(&["max_completion_tokens"]) => {
                Some(Self { completion_limit: true, ..self })
            }
            () if !self.chance && is_about(&["temperature"]) => Some(Self { chance: true, ..self }),
            () if thoughts.is_some() && is_about(&["reasoning_content"]) => thoughts,
            () if is_about(&["effort", "reasoning", "think"]) => efforts.or(order),
            () => order.or(efforts),
        }
    }
}

/// Sends a request, in another form if the service refuses the usual one.
pub async fn begin(
    http: &Http,
    model: &Model,
    path: &str,
    body: &(dyn Fn(Wants) -> Value + Sync),
) -> Result<BoxStream<'static, Result<Value>>> {
    let known = http.wants(model);
    let (mut wants, mut asked, mut first) = (known, body(known), None);
    loop {
        let error = match http.events(model, path, &asked).await {
            Ok(events) => {
                if wants != known {
                    http.wants_from_now_on(model, wants);
                }
                return Ok(events);
            }
            Err(error) => error,
        };
        // Not everything makes a difference to every request.
        let next = std::iter::successors(wants.after(&error), |wants| wants.after(&error))
            .map(|wants| (wants, body(wants)))
            .find(|(_, body)| *body != asked);
        let Some(next) = next else { return Err(first.unwrap_or(error)) };
        (wants, asked) = next;
        first.get_or_insert(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Endpoint, Protocol};

    #[test]
    fn a_refused_request_is_tried_in_another_form() {
        let usual = Wants::default();
        let (thoughts, order) = (Wants { thoughts: true, ..usual }, Wants { order: true, ..usual });
        let missing = "The reasoning_content in the thinking mode must be passed back to the API.";
        assert_eq!(usual.after(&Error::Rejected(missing.into())), Some(thoughts));
        assert_eq!(usual.after(&Error::Rejected("Unexpected role 'user' after role 'tool'".into())), Some(order));
        let template = Error::unavailable("Jinja Exception: Conversation roles must alternate user/assistant");
        assert_eq!(usual.after(&template), Some(order));
        assert_eq!(usual.after(&Error::unavailable("Overloaded")), None);
        assert_eq!(usual.after(&Error::TooLong), None);
        assert_eq!(usual.after(&Error::Rejected("This model cannot read images".into())), None);
        let limit = "Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens' instead.";
        let newer = Wants { completion_limit: true, ..usual };
        assert_eq!(usual.after(&Error::Rejected(limit.into())), Some(newer));
        let fixed = "Unsupported value: 'temperature' does not support 0 with this model.";
        assert_eq!(usual.after(&Error::Rejected(fixed.into())), Some(Wants { chance: true, ..usual }));
        // Whatever it says, there is an end to it.
        for said in [missing, limit, fixed, "\"llama3\" does not support thinking", "Bad request"] {
            let error = Error::Rejected(said.into());
            assert!(std::iter::successors(Some(usual), |wants| wants.after(&error)).count() <= 6);
        }
    }

    #[test]
    fn a_model_is_told_an_effort_that_it_knows() {
        let model = |effort| Model {
            endpoint: Endpoint {
                protocol: Protocol::OpenAiChat,
                base_url: None,
                api_key: None,
                plan: false,
                passes_on: false,
            },
            name: "some".into(),
            context_window: 100_000,
            max_output: 4_000,
            effort,
            web_search: false,
            price: None,
        };
        let refused = Error::Rejected("reasoning_effort 'medium' is not supported with this model".into());
        let all = Wants::default();
        let less = all.after(&refused).unwrap();
        let none = less.after(&refused).unwrap();
        let said = |effort| [all, less, none].map(|wants| wants.effort(&model(effort)));
        assert_eq!(said(Effort::Low), [Some("low"), Some("low"), None]);
        assert_eq!(said(Effort::Medium), [Some("medium"), Some("high"), None]);
        assert_eq!(said(Effort::XHigh), [Some("xhigh"), Some("high"), None]);
    }
}
