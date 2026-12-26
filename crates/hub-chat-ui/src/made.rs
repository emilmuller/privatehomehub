//! Which model did something: in a few words for the line that is always there, and with everything for those who look.

use gpui_kit::SharedString;
use hub_client::protocol::{
    activity::Sent,
    ai::{Absence, AiChoice, AiEffort, Cost, CostOf, Instead, Made},
};

/// How hard a model can think, and what that means for whoever chooses it.
pub const EFFORTS: [(AiEffort, &str, &str); 4] = [
    (AiEffort::Low, "Low", "Fastest and cheapest"),
    (AiEffort::Medium, "Medium", "Good for most things"),
    (AiEffort::High, "High", "Better at hard tasks, but slower"),
    (AiEffort::Highest, "Max", "Slowest and most expensive"),
];

pub fn effort_name(effort: AiEffort) -> &'static str {
    EFFORTS.iter().find(|(one, ..)| *one == effort).map_or("", |(_, name, _)| name)
}

/// Which model it was, how many milliseconds all of it took and what it cost, in a few words.
pub fn in_short(made: &[Made], took: u64) -> Option<SharedString> {
    let mut names: Vec<&str> = Vec::new();
    for one in made {
        if !names.contains(&one.by.name.as_str()) {
            names.push(&one.by.name);
        }
    }
    if names.is_empty() {
        return None;
    }
    let place = if made.iter().all(|one| one.by.at_home) { " (local)" } else { "" };
    let who = match made.iter().rev().find_map(|one| Some((&one.by.name, one.instead.as_ref()?))) {
        Some((standin, instead)) => format!("{standin}{place}, fallback for {}", instead.of),
        None => format!("{}{place}", names.join(" and ")),
    };
    let seconds = took.div_ceil(1000);
    let time = if seconds < 90 { format!("{seconds} s") } else { format!("{} min", (seconds + 30) / 60) };
    let mut words = format!("{who} · {time}");
    let dollars = made.iter().map(|one| one.dollars).sum::<f64>();
    if dollars > 0. {
        words.push_str(&format!(" · {}", price(dollars)));
    }
    Some(words.into())
}

/// Which model it was, and whether anything left the home for it.
pub fn name_of(by: &AiChoice) -> String {
    match by.at_home {
        true => format!("{} (local)", by.name),
        false => format!("{} ({}, cloud)", by.name, by.provider),
    }
}

/// What left the home, one line for each thing and where it went: `duckduckgo.com: Web search: “…”`.
pub fn sent_in_full(all: &[Sent]) -> Vec<SharedString> {
    let mut lines: Vec<SharedString> = Vec::new();
    for Sent { to, what } in all {
        let line = format!("{to}: {what}").into();
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

/// What the providers of the models got, which is all that the models read, unless they run at home.
pub fn read_elsewhere(made: &[Made]) -> Vec<Sent> {
    let mut all: Vec<Sent> = Vec::new();
    for one in made.iter().filter(|one| !one.by.at_home) {
        let sent = Sent { to: one.by.provider.clone(), what: format!("Everything {} read for this", one.by.name) };
        if !all.contains(&sent) {
            all.push(sent);
        }
    }
    all
}

/// What the money went to, most of it first.
pub fn costs(made: &[Made]) -> Vec<SharedString> {
    let mut all: Vec<Cost> = Vec::new();
    for cost in made.iter().flat_map(|one| &one.costs) {
        match all.iter_mut().find(|known| known.of == cost.of) {
            Some(sum) => {
                sum.dollars += cost.dollars;
                sum.tokens += cost.tokens;
            }
            None => all.push(cost.clone()),
        }
    }
    all.sort_by(|one, other| other.dollars.total_cmp(&one.dollars));
    let line = |Cost { of, tokens, dollars }: Cost| {
        let name = match of {
            CostOf::Instructions => "Instructions",
            CostOf::Tools => "Tools",
            CostOf::Background => "Background",
            CostOf::Conversation => "Conversation",
            CostOf::Output => "Output",
            CostOf::WebSearch => return format!("Web search: {}", in_parts_of_a_cent(dollars)).into(),
        };
        format!("{name}: {} ({} tokens)", in_parts_of_a_cent(dollars), thousands(tokens)).into()
    };
    all.into_iter().map(line).collect()
}

fn thousands(count: u64) -> String {
    let digits = count.to_string();
    let parts: Vec<&str> = digits.as_bytes().rchunks(3).rev().filter_map(|part| str::from_utf8(part).ok()).collect();
    parts.join("\u{a0}")
}

pub fn price(dollars: f64) -> String {
    if dollars < 0.01 { "less than $0.01".into() } else { format!("${dollars:.2}") }
}

/// To a hundredth of a cent, for whoever wants to know what the parts of an answer cost.
fn in_parts_of_a_cent(dollars: f64) -> String {
    if dollars < 0.0001 { "less than $0.0001".into() } else { format!("${dollars:.4}") }
}

/// The same for each model, with everything there is to know.
pub fn in_full(made: &[Made]) -> Vec<SharedString> {
    let mut all: Vec<Made> = Vec::new();
    for one in made {
        match all.iter_mut().find(|sum| sum.by == one.by) {
            Some(sum) => {
                sum.dollars += one.dollars;
                sum.read += one.read;
                sum.remembered += one.remembered;
                sum.written += one.written;
                sum.milliseconds += one.milliseconds;
                sum.requests = sum.requests.zip(one.requests).map(|(sum, more)| sum + more);
            }
            None => all.push(one.clone()),
        }
    }
    let words = |sum: Made| {
        let place = if sum.by.at_home { "local" } else { "cloud" };
        let place = match (sum.by.own, sum.by.plan) {
            (true, true) => format!("{place}, your plan"),
            (true, false) => format!("{place}, your account"),
            (false, _) => place.to_owned(),
        };
        let times = match sum.requests {
            Some(1) => " 1 request.".to_owned(),
            Some(times) => format!(" {times} requests."),
            None => String::new(),
        };
        let cost = match sum.dollars {
            dollars if dollars > 0. => in_parts_of_a_cent(dollars),
            _ if sum.by.plan => "included in your plan".into(),
            _ => "free".into(),
        };
        format!(
            "{} ({}), {}, {place}.{times} Input: {} tokens ({} cached). Output: {} tokens. Cost: {cost}.",
            sum.by.name,
            sum.by.model,
            sum.by.provider,
            thousands(sum.read),
            thousands(sum.remembered),
            thousands(sum.written),
        )
        .into()
    };
    let why = made.iter().filter_map(|one| one.instead.as_ref()).map(why_absent);
    let mut whys: Vec<SharedString> = Vec::new();
    for why in why {
        if !whys.contains(&why) {
            whys.push(why);
        }
    }
    whys.into_iter().chain(all.into_iter().map(words)).collect()
}

fn why_absent(Instead { of, why }: &Instead) -> SharedString {
    match why {
        Absence::Unreachable => format!("{of} didn't respond."),
        Absence::NoCredit => format!("The account for {of} is out of credit."),
        Absence::PlanUsedUp => format!("Your plan for {of} has reached its usage limit."),
        Absence::SignedOut => format!("{of} needs you to sign in to its provider again."),
        Absence::KeyRefused => format!("The provider of {of} rejected the API key."),
        Absence::LimitReached => format!("{of} is paused because you've reached this month's limit."),
        Absence::Failed => format!("{of} couldn't continue this chat."),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_whether_a_model_is_at_home() {
        let by = AiChoice { name: "Claude Haiku 5.5".into(), provider: "Claude".into(), ..AiChoice::default() };
        assert_eq!(name_of(&by), "Claude Haiku 5.5 (Claude, cloud)");
        assert_eq!(name_of(&AiChoice { name: "Qwen".into(), at_home: true, ..by }), "Qwen (local)");
    }
}
