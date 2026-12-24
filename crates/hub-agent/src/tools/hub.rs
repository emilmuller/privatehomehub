//! Does what people do in the app, see [`deeds`].

use hub_protocol::ai::Area;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{Failure, Job, Output, Request, Work, cut};
use crate::{
    account::WorksFor,
    deeds::{self, Deed, Effect},
};

const LONGEST_ANSWER: usize = 24_000;

#[derive(Deserialize, JsonSchema)]
pub struct UseHubInput {
    /// What you do, in a few words of the person's language, such as: adding Leo's football calendar. They see it.
    what: String,
    /// One of the names in the list.
    action: String,
    /// What the action takes, by name.
    #[serde(default)]
    input: Map<String, Value>,
}

fn deed(input: &UseHubInput) -> Result<&'static Deed, Failure> {
    let found = deeds::find(&input.action);
    found.ok_or_else(|| Failure(format!("There is no action called {}. Take one from the list", input.action)))
}

pub struct UseHub;

impl Job for UseHub {
    type Input = UseHubInput;
    const NAME: &'static str = "use_hub";
    const ABOUT: &'static str = "";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn cannot_undo(_: &Work, input: &Self::Input) -> Option<String> {
        let is_open = deeds::find(&input.action).is_none_or(|deed| deed.is_harmless);
        (!is_open).then(|| format!("The hub cannot undo {}", input.action))
    }

    fn about() -> String {
        format!(
            "Does what the person could do in the app themselves, by the same rules. Use it instead of SQL for what \
             is in this list, and the app for what is in neither: say where they find it. Ids come from other actions, \
             the databases or the calendar.\n{}",
            deeds::list()
        )
    }

    fn title(input: &Self::Input) -> String {
        input.what.clone()
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let deed = deed(input)?;
        let asks = match deed.effect {
            Effect::Looks | Effect::Mine => false,
            Effect::Shared => work.is_private(),
            Effect::Final => true,
        };
        Ok(asks.then(|| Request {
            keys: vec![format!("hub:{}", deed.name)],
            question: format!("{}?", input.what.trim_end_matches(['.', '?', '!'])),
            details: details(deed, &input.input),
            can_always: deed.effect != Effect::Final,
            always: None,
        }))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let deed = deed(&input)?;
        let WorksFor::Person { user, .. } = &work.account.works_for else { return Err(Failure("Not here".into())) };
        let zone = work.account.time_zone().await?;
        let request = deed.request(input.input, &zone).map_err(Failure)?;
        let hands = work.account.hub.hands().ok_or_else(|| Failure("The hub is still starting".into()))?;
        let (status, answer) = hands.ask(*user, request).await?;
        if !(200..300).contains(&status) {
            let why = answer["title"].as_str().map_or_else(|| answer.to_string(), str::to_owned);
            return Err(Failure(format!("That failed: {why}")));
        }
        let answer = deed.shorten.map_or_else(|| answer.clone(), |shorten| shorten(answer.clone()));
        let text = if answer.is_null() && deed.effect != Effect::Looks { "Done.".into() } else { answer.to_string() };
        Ok(Output { text: cut(&text, LONGEST_ANSWER), private: deed.private })
    }
}

/// What exactly would happen, for whoever has to say yes. The AI wrote the question, and the hub writes this.
fn details(deed: &Deed, input: &Map<String, Value>) -> String {
    let mut lines = vec![format!("{} ({})", deed.about, deed.name)];
    lines.extend(input.iter().map(|(name, value)| match value.as_str() {
        Some(text) => format!("{name}: {text}"),
        None => format!("{name}: {value}"),
    }));
    lines.join("\n")
}
