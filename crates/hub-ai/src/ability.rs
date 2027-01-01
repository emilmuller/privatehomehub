//! How good models are, as far as somebody has measured it. It is only for a first order that people can change.

use std::cmp::Ordering;

use crate::{Model, Price};

/// The words in the names of models that belong together, and how good their versions are, the oldest first.
type Family = (&'static [&'static str], &'static [((u32, u32), f64)]);

/// From the Artificial Analysis Intelligence Index 5.1, as of December 31, 2026. Each at the highest effort. The ones with more
/// words come first.
const MEASURED: &[Family] = &[
    (&["claude", "fable"], &[((5, 2), 62.)]),
    (&["claude", "mythos"], &[((5, 2), 62.)]),
    (&["claude", "opus"], &[((5, 5), 55.), ((5, 6), 65.)]),
    (&["claude", "sonnet"], &[((5, 5), 52.), ((5, 6), 59.)]),
    (&["claude", "haiku"], &[((5, 5), 34.)]),
    (&["gpt", "astra"], &[((6, 3), 61.)]),
    (&["gpt", "sol"], &[((6, 2), 54.)]),
    (&["gpt", "terra"], &[((6, 1), 47.)]),
    (&["gpt", "luna"], &[((6, 0), 24.)]),
    (&["gemini", "neon"], &[((4, 0), 59.)]),
    (&["gemini", "carbon"], &[((4, 0), 55.)]),
    (&["gemini", "helium"], &[((4, 0), 55.)]),
    (&["gemini", "hydrogen"], &[((4, 0), 51.)]),
    (&["kimi", "flash"], &[((3, 2), 44.)]),
    (&["kimi", "pro"], &[((3, 1), 43.)]),
    (&["deepseek", "flash"], &[((4, 1), 40.)]),
    (&["muse", "wonder"], &[((1, 0), 40.)]),
    (&["qwen", "max"], &[((4, 0), 39.)]),
    (&["mistral", "flash"], &[((5, 0), 37.)]),
    (&["mistral", "nano"], &[((5, 0), 34.)]),
    (&["mistral", "large"], &[((4, 0), 24.)]),
    (&["glm", "flash"], &[((5, 3), 26.)]),
    (&["glm"], &[((5, 4), 37.)]),
    (&["grok"], &[((4, 7), 34.)]),
    (&["minimax"], &[((4, 0), 43.)]),
];

/// What to assume of a model that nobody knows anything about, and of one that somebody runs at home.
const UNKNOWN: f64 = 20.;
const UNKNOWN_AT_HOME: f64 = 10.;

/// What its name says about a model, such as `anthropic/claude-opus-5.6` or `qwen4:35b-a3b`.
#[derive(Debug, Default, PartialEq)]
struct Named {
    words: Vec<String>,
    version: Option<(u32, u32)>,
    /// Billions of parameters.
    size: Option<f64>,
}

impl Named {
    fn of(name: &str) -> Self {
        let name = name.to_lowercase();
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
        let mut named = Self::default();
        let mut whole = None;
        for part in name.split(|sign: char| !sign.is_ascii_alphanumeric() && sign != '.') {
            let digits = part.find(|sign: char| sign.is_ascii_digit()).unwrap_or(part.len());
            let (word, number) = part.split_at(digits);
            if let Some(size) = number.strip_suffix('b').and_then(|size| size.parse().ok()) {
                // The `a3b` after the size is how much of it works at a time.
                if word.is_empty() {
                    named.size = named.size.or(Some(size));
                }
                continue;
            }
            if !word.is_empty() {
                named.words.push(word.into());
            }
            let mut numbers = number.split('.').map(str::parse::<u32>);
            // A long one is a date.
            let first = numbers.next().and_then(Result::ok).filter(|first| *first < 100);
            let second = numbers.next().and_then(Result::ok);
            match (named.version, whole.take(), first, second) {
                (None, _, Some(first), second) => {
                    named.version = Some((first, second.unwrap_or(0)));
                    whole = second.is_none().then_some(first);
                }
                // Some write `5-6` instead of `5.6`.
                (Some(_), Some(before), Some(minor), None) if word.is_empty() => named.version = Some((before, minor)),
                _ => {}
            }
        }
        named
    }

    fn measured(&self) -> Option<f64> {
        let has = |word: &&str| self.words.iter().any(|one| one == word);
        let (_, versions) = MEASURED.iter().find(|(words, _)| words.iter().all(|word| has(word)))?;
        let (newest, oldest) = (versions.last()?, versions.first()?);
        let Some(version) = self.version else { return Some(newest.1) };
        // One that came out after this list is at least as good as the one before it.
        let known = versions.iter().rev().find(|(known, _)| *known <= version);
        let number = |(major, minor): (u32, u32)| f64::from(major) + f64::from(minor) / 10.;
        Some(known.map_or_else(|| oldest.1 * (number(version) / number(oldest.0)).powi(2), |(_, score)| *score))
    }
}

/// About how good a model is, from 0 to 100. Where nobody has measured it, its size says something, and then its price.
pub fn ability(model: &Model) -> f64 {
    let named = Named::of(&model.name);
    let by_size = named.size.map(|size| (1. + 15. * size.max(1.).log10()).min(40.));
    let price = model.price.or_else(|| Price::known(&model.name)).filter(|price| price.output > 0.);
    let by_price = || price.map(|price| (30. + 10. * price.output.log10()).clamp(5., 45.));
    let unknown = || if model.is_at_home() { UNKNOWN_AT_HOME } else { UNKNOWN };
    by_size.or_else(|| named.measured()).or_else(by_price).unwrap_or_else(unknown)
}

/// Puts the better one first. Of two that are as good as each other it is the cheaper one.
pub fn better(one: &Model, other: &Model) -> Ordering {
    let dollars = |model: &Model| Price::of(model).map_or(0., |price| price.output);
    ability(other).total_cmp(&ability(one)).then_with(|| dollars(one).total_cmp(&dollars(other)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Endpoint, Protocol};

    fn model(name: &str, output: Option<f64>) -> Model {
        let endpoint =
            Endpoint { protocol: Protocol::Claude, base_url: None, api_key: None, plan: false, passes_on: false };
        let price = output.map(|output| Price { input: output / 5., cached: output / 50., output });
        Model {
            endpoint,
            name: name.into(),
            context_window: 200_000,
            max_output: 8_000,
            effort: Default::default(),
            web_search: false,
            price,
        }
    }

    #[test]
    fn names_say_which_model_it_is() {
        let of = |name| {
            let Named { words, version, size } = Named::of(name);
            (words.join(" "), version, size)
        };
        assert_eq!(of("claude-opus-5-6"), ("claude opus".into(), Some((5, 6)), None));
        assert_eq!(of("anthropic/claude-opus-5.6:beta"), ("claude opus beta".into(), Some((5, 6)), None));
        assert_eq!(of("claude-opus-5-20260301"), ("claude opus".into(), Some((5, 0)), None));
        assert_eq!(of("gpt-6.3-astra"), ("gpt astra".into(), Some((6, 3)), None));
        assert_eq!(of("kimi-k3.2-flash"), ("kimi k flash".into(), Some((3, 2)), None));
        assert_eq!(of("qwen4:35b-a3b"), ("qwen".into(), Some((4, 0)), Some(35.)));
        assert_eq!(of("gemini-helium"), ("gemini helium".into(), None, None));
        assert_eq!(of("deepseek-v4.1-flash-1214"), ("deepseek v flash".into(), Some((4, 1)), None));
    }

    #[test]
    fn the_best_one_comes_first() {
        let mut all = [
            model("qwen4:8b", None),
            model("claude-haiku-5-5", None),
            model("somebody/new-thing", Some(10.)),
            model("claude-opus-4-8", None),
            model("gpt-6.3-astra", None),
            model("something", None),
            model("claude-opus-5-6", None),
            model("gemma5:120b", None),
            // Newer than the list.
            model("claude-sonnet-6", None),
        ];
        all.sort_by(better);
        let names: Vec<_> = all.iter().map(|model| model.name.as_str()).collect();
        let best = ["claude-opus-5-6", "gpt-6.3-astra", "claude-sonnet-6", "claude-opus-4-8", "somebody/new-thing"];
        let rest = ["claude-haiku-5-5", "gemma5:120b", "something", "qwen4:8b"];
        assert_eq!(names, [&best[..], &rest[..]].concat());
    }

    #[test]
    fn of_two_that_are_as_good_it_is_the_cheaper_one() {
        let mut all = [model("one", Some(20.)), model("two", Some(1.)), model("gemini-4-carbon", Some(9.))];
        all[0].name = "gemini-helium".into();
        all.sort_by(better);
        assert_eq!(all[0].name, "gemini-4-carbon");
    }
}
