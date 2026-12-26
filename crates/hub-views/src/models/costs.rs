//! What the AI costs and may cost, in words.

use hub_protocol::ai::{AiPrice, AiProvider, AiSpending};
use hub_words::dollars;

use super::uses;

/// What a million tokens cost.
pub fn price(price: AiPrice) -> String {
    if price.output == 0. && price.input == 0. {
        return "Free".into();
    }
    format!("${} input, ${} output per million tokens", short(price.input), short(price.output))
}

/// Without zeros that say nothing.
pub fn short(dollars: f64) -> String {
    let text = format!("{dollars:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// How many tokens the AI may use for each person and day when nobody asked it to do something.
pub const ALLOWANCES: [(u64, &str, &str); 4] = [
    (0, "None", "No scheduled tasks or suggestions"),
    (500_000, "Low", "500,000 tokens a day"),
    (2_000_000, "Medium", "2 million tokens a day"),
    (10_000_000, "High", "10 million tokens a day"),
];

/// How many dollars the AI may cost in a month.
pub const LIMITS: [Option<u32>; 7] = [Some(5), Some(10), Some(20), Some(50), Some(100), Some(200), None];

/// Whether somebody has to pay for each answer.
pub fn costs(provider: &AiProvider) -> bool {
    provider.account.is_none() && (provider.address.is_none() || provider.has_key)
}

/// What most of it went to, such as `Messages $1.20 · Wiki $0.40`. Nothing before there is anything to tell apart.
pub fn what_for(spending: &AiSpending) -> Option<String> {
    let mut uses: Vec<_> = spending.uses.iter().filter(|(_, spent)| **spent >= 0.01).collect();
    uses.sort_by(|one, other| other.1.total_cmp(one.1));
    let words: Vec<_> =
        uses.iter().map(|(what, spent)| format!("{} {}", uses::name(**what), dollars(**spent))).collect();
    (words.len() > 1).then(|| words.join(" · "))
}
