//! What a step does to a page, for whoever has to decide whether it may happen, and for people who want to know what did.

use hub_protocol::ai::page::{Step, Way};
use percent_encoding::percent_decode_str;
use serde::Deserialize;

use crate::{Result, tab::Tab};

/// What a step uses, as the page describes it. A page can call things whatever it likes, so a name proves nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Target {
    /// What it is, such as `button` or `field`.
    pub kind: String,
    pub name: String,
    /// Where a link leads. Nothing for one that does something on the page instead.
    #[serde(default)]
    pub leads_to: Option<String>,
    /// It sends something in which somebody pays, such as a form with the number of a card.
    #[serde(default)]
    pub pays: bool,
    /// Only people type there, because it is for a password, a code or the number of a card.
    #[serde(default)]
    pub is_secret: bool,
}

/// What only says something in a form, and does nothing before the form is sent.
const ONLY_SETS: &[&str] = &["field", "checkbox", "radio", "choice", "combobox", "tab", "file"];

/// Whether opening an address might do something, such as `/subscription/cancel?id=7`. It should not, but on some websites
/// it does. Mostly there is only a page behind it, so this is for finding out which ones are worth a closer look.
pub fn may_act(address: &str) -> bool {
    const WORDS: &[&str] = &["book", "buy", "kjop", "kjøp", "kop", "köp", "pay", "send", "vote"];
    // In the languages that most websites here are in, without their endings.
    const PARTS: &[&str] = &[
        "accept",
        "achet",
        "acquist",
        "activat",
        "annul",
        "approv",
        "authori",
        "avbest",
        "avbok",
        "avbryt",
        "bekraeft",
        "bekräft",
        "bekreft",
        "bestaetig",
        "bestätig",
        "bestel",
        "bestil",
        "betaal",
        "betal",
        "bevestig",
        "bezahl",
        "cancel",
        "checkout",
        "compra",
        "conferm",
        "confirm",
        "delet",
        "elimin",
        "fjern",
        "godkend",
        "godkjenn",
        "godkänn",
        "kauf",
        "kuendig",
        "kündig",
        "loesch",
        "logout",
        "lösch",
        "oppsig",
        "opzeg",
        "payer",
        "purchas",
        "radera",
        "remov",
        "resili",
        "revok",
        "signout",
        "slett",
        "stornier",
        "submit",
        "subscri",
        "supprim",
        "transfer",
        "uppsäg",
        "verwijder",
    ];
    let place = address.split_once("://").map_or(address, |(_, rest)| rest);
    let path = place.find(['/', '?']).map_or("", |at| &place[at..]);
    // Letters can be written in other ways there.
    let path = percent_decode_str(path).decode_utf8_lossy();
    let mut apart = String::new();
    let mut was_small = false;
    for letter in path.chars() {
        // `buyNow` is two words.
        if was_small && letter.is_uppercase() {
            apart.push(' ');
        }
        was_small = letter.is_lowercase();
        apart.extend(letter.to_lowercase());
    }
    apart
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| WORDS.contains(&word) || PARTS.iter().any(|part| word.contains(part)))
}

/// One step on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Deed {
    /// Its place among the steps, beginning with 0.
    pub number: usize,
    /// The page it happens on.
    pub address: String,
    pub step: Step,
    /// What it uses. For a key that is what has the focus.
    pub target: Option<Target>,
}

impl Deed {
    /// Whether it can set something off, such as an order. Typing, scrolling and opening another page does not.
    pub fn sets_off(&self) -> bool {
        let is_link = self
            .target
            .as_ref()
            .is_some_and(|target| target.leads_to.as_ref().is_some_and(|address| !may_act(address)) && !target.pays);
        let is_field = self.target.as_ref().is_some_and(|target| target.kind == "field");
        match &self.step {
            Step::Click(_) => {
                !is_link && !self.target.as_ref().is_some_and(|target| ONLY_SETS.contains(&&*target.kind))
            }
            Step::Type { enter, .. } => *enter,
            Step::Press(key) => match key.rsplit('+').next().unwrap_or_default().to_ascii_lowercase().as_str() {
                "enter" => !is_link,
                // Many websites have keys for things such as sending or deleting. In a field they only write.
                other => {
                    let sets_off = other.chars().count() == 1 || matches!(other, "space" | "delete" | "backspace");
                    let is_with_others =
                        key.contains('+') && key.len() > 1 && !key.to_lowercase().starts_with("shift+");
                    sets_off && (!is_field || is_with_others)
                }
            },
            Step::Choose { .. } | Step::Scroll(_) | Step::Back | Step::Wait(_) => false,
        }
    }

    /// In words for people while it goes on, such as `Clicking “Search”`.
    pub fn words(&self) -> String {
        let name = self.target.as_ref().map(|target| target.name.trim()).filter(|name| !name.is_empty());
        let inside = name.map(|name| format!(" in “{name}”")).unwrap_or_default();
        match &self.step {
            Step::Click(_) => name.map_or("Clicking on the page".into(), |name| format!("Clicking “{name}”")),
            Step::Type { text, enter, .. } => {
                let enter = if *enter { " and pressing Enter" } else { "" };
                // Nobody gets to read a password, also when it isn't known what the field is for.
                let what = match text.as_str() {
                    _ if self.target.as_ref().is_none_or(|target| target.is_secret) => "Typing".to_owned(),
                    "" => "Clearing the text".into(),
                    text => format!("Typing “{text}”"),
                };
                format!("{what}{inside}{enter}")
            }
            Step::Choose { option, .. } => format!("Choosing “{option}”{inside}"),
            Step::Press(key) => format!("Pressing {key}"),
            Step::Scroll(Way::Down) => "Scrolling down".into(),
            Step::Scroll(Way::Up) => "Scrolling up".into(),
            Step::Scroll(Way::End) => "Scrolling to the end".into(),
            Step::Back => "Going back".into(),
            Step::Wait(seconds) => format!("Waiting {seconds} s"),
        }
    }
}

/// A step that somebody is asked about before it happens.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub deed: Deed,
    /// What stands around it on the page, such as what is in the cart and what it costs.
    pub around: String,
}

impl Plan {
    /// Whether this is still what somebody has seen. Words may have changed since, such as how long something is
    /// reserved, but no amount.
    pub(crate) fn is_still(&self, now: &Self) -> bool {
        let of = |plan: &Self| (hub_sites::host(&plan.deed.address), plan.deed.step.clone(), plan.deed.target.clone());
        of(self) == of(now) && amounts(&self.around) == amounts(&now.around)
    }
}

/// Everything in a text that looks like money, such as `1 249,00` and `$5`.
fn amounts(text: &str) -> Vec<String> {
    let letters: Vec<char> = text.chars().collect();
    let digit = |at: usize| letters.get(at).is_some_and(char::is_ascii_digit);
    let mut found = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        if !digit(at) {
            at += 1;
            continue;
        }
        let from = at;
        // Thousands are apart in many ways.
        while digit(at) || digit(at + 1) && matches!(letters[at], '.' | ',' | '\'' | '’') || is_thousand(&letters, at)
        {
            at += 1;
        }
        let number: String = letters[from..at].iter().filter(|c| !c.is_whitespace()).collect();
        let before: String = letters[from.saturating_sub(4)..from].iter().collect();
        let after: String = letters[at..(at + 4).min(letters.len())].iter().collect();
        let has_cents = at - from > 3 && matches!(letters[at - 3], '.' | ',');
        if has_cents || is_currency(before.split_whitespace().last()) || is_currency(after.split_whitespace().next()) {
            found.push(number);
        }
    }
    found
}

/// Whether there is a space with three more digits behind it.
fn is_thousand(letters: &[char], at: usize) -> bool {
    let Some([space, group @ ..]) = letters.get(at..(at + 4).min(letters.len())) else { return false };
    space.is_whitespace()
        && *space != '\n'
        && group.len() == 3
        && group.iter().all(char::is_ascii_digit)
        && !letters.get(at + 4).is_some_and(char::is_ascii_digit)
}

fn is_currency(word: Option<&str>) -> bool {
    let is_dash = word.is_some_and(|word| word.starts_with(",-"));
    is_dash
        || word.map(|word| word.trim_matches(['.', ',', ':', ';', ')', '('])).is_some_and(|word| {
            word.contains(['$', '€', '£', '¥', '₹', '₩', '₽', '₺', '₴', '₪', '฿', '₫', '₦', '₱', '₿', '₸', '₾', '₼'])
                || word.eq_ignore_ascii_case("kr")
                || word.eq_ignore_ascii_case("zł")
                || word.len() == 3 && word.chars().all(|c| c.is_ascii_uppercase())
        })
}

/// Goes along with the steps on a page.
pub trait Along: Send {
    /// Right before a step. An error stops there, and the step does not happen.
    fn before(&mut self, _deed: &Deed) -> impl Future<Output = Result<()>> + Send {
        async { Ok(()) }
    }

    /// Right after a step that worked.
    fn after(&mut self, _deed: &Deed, _tab: &Tab) -> impl Future<Output = ()> + Send {
        async {}
    }
}

/// Nobody goes along.
pub struct Alone;

impl Along for Alone {}

#[cfg(test)]
mod tests {
    use super::*;

    fn deed(step: Step, kind: &str, leads_to: Option<&str>) -> Deed {
        let target = Target {
            kind: kind.into(),
            name: "Search".into(),
            leads_to: leads_to.map(Into::into),
            ..Target::default()
        };
        Deed { number: 0, address: "https://example.com/tea".into(), step, target: Some(target) }
    }

    #[test]
    fn some_steps_set_something_off() {
        let press = |key: &str| Step::Press(key.into());
        for (step, kind, leads_to, sets_off) in [
            (Step::Click(1), "button", None, true),
            (Step::Click(1), "link", None, true),
            (Step::Click(1), "link", Some("https://example.com/tea"), false),
            (Step::Click(1), "link", Some("https://example.com/subscription/cancel?id=7"), true),
            (Step::Click(1), "field", None, false),
            (press("Enter"), "field", None, true),
            (press("Space"), "button", None, true),
            (press("Space"), "field", None, false),
            (press("e"), "", None, true),
            (press("e"), "field", None, false),
            (press("Control+Enter"), "field", None, true),
            (press("Control+e"), "field", None, true),
            (press("ArrowDown"), "", None, false),
            (Step::Back, "", None, false),
        ] {
            assert_eq!(deed(step.clone(), kind, leads_to).sets_off(), sets_off, "{step:?} {kind}");
        }
    }

    #[test]
    fn some_addresses_are_worth_a_closer_look() {
        for (address, may) in [
            ("https://example.com", false),
            ("https://cancel.example.com/tea", false),
            ("https://example.com/orders/4711?page=2", false),
            ("https://example.com/facebook", false),
            ("https://example.com/buyNow?id=7", true),
            ("https://example.com/orders?do=deleteAll", true),
            ("https://example.com/orders?do=%64elete", true),
            ("https://example.no/ordre/4711/avbestilling", true),
            ("https://example.de/konto/l%C3%B6schen", true),
        ] {
            assert_eq!(may_act(address), may, "{address}");
        }
    }

    #[test]
    fn a_plan_is_only_for_what_was_seen() {
        let plan = |around: &str| Plan { deed: deed(Step::Click(1), "button", None), around: around.into() };
        let seen = plan("3 things, 249,00 kr. Reserved for you for 05:00");
        assert!(seen.is_still(&plan("3 things, 249,00 kr. Reserved for you for 04:59")));
        assert!(!seen.is_still(&plan("3 things, 1 249,00 kr. Reserved for you for 05:00")));
        assert!(!seen.is_still(&plan("3 things, 249,00 kr and 39,00 kr. Reserved for you")));
        assert_eq!(
            amounts("$5, €1,299.50, NOK 300, 12 000 kr, 40 kr, 1.050,- and 3 pcs in 20 min"),
            ["5", "1,299.50", "300", "12000", "40", "1.050"]
        );
    }

    #[test]
    fn steps_are_said_in_words() {
        assert_eq!(deed(Step::Click(3), "button", None).words(), "Clicking “Search”");
        let kind = |text: &str, enter| Step::Type { into: 1, text: text.into(), enter };
        assert_eq!(deed(kind("tea", true), "field", None).words(), "Typing “tea” in “Search” and pressing Enter");
        let mut secret = deed(kind("1234", false), "field", None);
        secret.target.as_mut().unwrap().is_secret = true;
        assert_eq!(secret.words(), "Typing in “Search”");
        assert_eq!(Deed { target: None, ..secret }.words(), "Typing");
        assert_eq!(Deed { target: None, ..deed(Step::Click(3), "", None) }.words(), "Clicking on the page");
    }
}
