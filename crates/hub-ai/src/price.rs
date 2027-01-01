use serde::{Deserialize, Serialize};

use crate::{Model, Protocol, Usage};

/// What a provider charges, in dollars for a million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub input: f64,
    /// What it remembered from an earlier request.
    pub cached: f64,
    pub output: f64,
}

/// One search on the web by the provider.
const SEARCH: f64 = 0.01;

/// Claude charges this much more for reading what it is going to remember. Nobody else charges extra.
const REMEMBERING: f64 = 1.25;

/// Models change faster than this list. What is not in it costs as much as the most expensive one, because a limit
/// that is reached too early is better than one that does not hold.
const UNKNOWN: Price = Price { input: 10.0, cached: 1.0, output: 50.0 };

/// The beginning of the model's name, and dollars for input, cached input and output. The first one that fits counts.
const CLAUDE: &[(&str, [f64; 3])] = &[
    ("claude-fable-5-2", [8.0, 0.2, 40.0]),
    ("claude-mythos-5-2", [8.0, 0.2, 40.0]),
    ("claude-opus-5-6", [4.0, 0.2, 20.0]),
    ("claude-opus-5-5", [4.0, 0.2, 20.0]),
    ("claude-opus-5", [5.0, 0.5, 25.0]),
    ("claude-opus-4-8", [5.0, 0.5, 25.0]),
    ("claude-opus-4-7", [5.0, 0.5, 25.0]),
    ("claude-opus-4-6", [5.0, 0.5, 25.0]),
    ("claude-sonnet-5-6", [2.0, 0.1, 10.0]),
    ("claude-sonnet-5", [2.0, 0.2, 10.0]),
    ("claude-sonnet-4-6", [3.0, 0.3, 15.0]),
    ("claude-haiku-5-5", [0.1, 0.01, 0.5]),
    ("claude-haiku-4-5", [1.0, 0.1, 5.0]),
];

impl Price {
    /// A model at an address of one's own that wants no key is free, and so is one that belongs to a subscription.
    pub fn of(model: &Model) -> Option<Self> {
        let endpoint = &model.endpoint;
        if endpoint.plan || endpoint.base_url.is_some() && endpoint.api_key.is_none() {
            return None;
        }
        Some(model.price.or_else(|| Self::known(&model.name)).unwrap_or(UNKNOWN))
    }

    pub fn known(model: &str) -> Option<Self> {
        let (_, [input, cached, output]) = CLAUDE.iter().find(|(name, _)| model.starts_with(name))?;
        Some(Self { input: *input, cached: *cached, output: *output })
    }
}

/// Dollars for one answer of this model.
pub fn cost(model: &Model, usage: Usage) -> f64 {
    let Some(price) = Price::of(model) else { return 0. };
    // The only model whose price depends on how much it reads.
    let long = if model.name.starts_with("claude-haiku-5-5") && usage.input > 100_000 { 5. } else { 1. };
    let remembering = if model.endpoint.protocol == Protocol::Claude { REMEMBERING } else { 1. };
    let new = usage.input.saturating_sub(usage.cached) as f64 * price.input * remembering;
    let tokens = new + usage.cached as f64 * price.cached + usage.output as f64 * price.output;
    long * tokens / 1e6 + usage.searches as f64 * SEARCH
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Effort, Endpoint};

    fn model(name: &str, base_url: Option<&str>, key: bool) -> Model {
        let endpoint = Endpoint {
            protocol: Protocol::Claude,
            base_url: base_url.map(Into::into),
            api_key: key.then(|| "key".into()),
            plan: false,
            passes_on: false,
        };
        Model {
            endpoint,
            name: name.into(),
            context_window: 200_000,
            max_output: 8000,
            effort: Effort::Low,
            web_search: false,
            price: None,
        }
    }

    #[test]
    fn adds_up_what_an_answer_costs() {
        let usage = Usage { input: 11_000, cached: 10_000, output: 1000, searches: 1 };
        let dollars = |model: &Model| (cost(model, usage) * 1e6).round() / 1e6;
        assert_eq!(dollars(&model("claude-opus-5-6", None, true)), 0.005 + 0.002 + 0.02 + 0.01);
        assert_eq!(dollars(&model("something-new", None, true)), 0.0125 + 0.01 + 0.05 + 0.01);
        assert_eq!(dollars(&model("qwen", Some("http://localhost:1234"), false)), 0.);
        // The newer one is not mistaken for the older one, whose name is the beginning of its own.
        assert_ne!(Price::of(&model("claude-opus-5-6", None, true)), Price::of(&model("claude-opus-5", None, true)));
    }
}
