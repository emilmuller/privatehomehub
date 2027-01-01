//! Passwords, codes that open something and the numbers of cards are never kept: not on a page, not as a memory and not as a
//! detail of somebody or something.
//!
//! Every tool says so to the AI, and a small model saves the password of the Wi-Fi all the same, for everyone at home to see.
//! So before one of them writes something down, a question of its own asks about each line alone, because a model overlooks a
//! password between other lines. What people write down themselves is their own business.

use futures::future::try_join_all;
use hub_protocol::ai::AiUse;
use hub_words::shortened;

use crate::{Asks, account::Account, chat, hidden, tidy, tools::Failure};

/// Whoever is asked sees nothing but the line. Both words have a meaning of their own, because small models that may say yes
/// or no say no to nearly everything.
const IS_IT_A_KEY: &str = "\
You sort sentences from a talk at home. Answer with one word.
- key: it says a password, a PIN, a code that opens, unlocks or switches off something, or the number of a card or a bank \
account, or how one of these is made up.
- plain: anything else, such as where a key, a password or a safe is, phone numbers, addresses, sizes, dates, prices, and \
what a machine shows when it is broken.";

pub(crate) const KEY: &str = "key";

/// Longer texts are read in parts.
const LONGEST: usize = 600;

pub(crate) fn question(text: &str) -> (&'static str, Asks) {
    (IS_IT_A_KEY, Asks::among(text.to_owned(), &[KEY, "plain"]))
}

/// Nothing is kept if one of these texts has a password in it, and whoever wrote it hears which one.
pub async fn keep_none(account: &Account, texts: &[&str]) -> Result<(), Failure> {
    let parts: Vec<&str> = texts.iter().flat_map(|text| parts(text)).collect();
    let found = match parts.iter().find(|part| looks_like_one(part)) {
        None if parts.is_empty() => return Ok(()),
        None => ask(account, &parts).await.unwrap_or_else(|error| {
            tracing::warn!("Nobody looked for passwords in something that the AI writes down: {error:#}");
            None
        }),
        found => found.copied(),
    };
    let Some(found) = found else { return Ok(()) };
    Err(Failure(format!(
        "Nothing is saved yet. “{}” says a password, a code or the number of a card, and these are kept nowhere. Leave it out, \
         and save the rest. Do not save it in another way. If it is something else, only a person can write it down.",
        shortened(found, 100)
    )))
}

async fn ask<'a>(account: &Account, parts: &[&'a str]) -> anyhow::Result<Option<&'a str>> {
    let line = tidy::line_for_all(account, AiUse::Wiki).await?;
    let occasion = account
        .occasion("keys", "Looked for passwords in something to save")
        .because("The assistant wanted to write it down");
    let answers = parts.iter().map(|part| {
        let (instructions, asks) = question(part);
        chat::ask(account, &line, "whether it is a password", &occasion, instructions, asks)
    });
    let answers = try_join_all(answers).await?;
    Ok(answers.iter().zip(parts).find(|(answer, _)| *answer == KEY).map(|(_, part)| *part))
}

/// The lines of a text without those that say nothing, and long ones in parts.
fn parts(text: &str) -> impl Iterator<Item = &str> {
    let lines =
        text.lines().map(str::trim).filter(|line| line.contains(char::is_alphanumeric) && !line.starts_with('#'));
    lines.flat_map(|line| {
        let mut rest = line;
        std::iter::from_fn(move || {
            let end = rest.char_indices().nth(LONGEST).map_or(rest.len(), |(end, _)| {
                rest[..end].rfind(char::is_whitespace).filter(|space| *space > 0).unwrap_or(end)
            });
            let (part, after) = rest.split_at(end);
            rest = after.trim_start();
            Some(part).filter(|part| !part.is_empty())
        })
    })
}

/// No model has to say so, and some don't.
fn looks_like_one(text: &str) -> bool {
    hidden::text(text) != text || has_card_number(text)
}

/// 13 to 19 digits, also in groups, of which the last one fits the others.
fn has_card_number(text: &str) -> bool {
    let is_part = |sign: char| sign.is_ascii_digit() || matches!(sign, ' ' | '-');
    text.split(|sign| !is_part(sign)).any(|run| {
        let digits: Vec<u32> = run.chars().filter_map(|sign| sign.to_digit(10)).collect();
        let sum = digits.iter().rev().enumerate().map(|(place, digit)| match place % 2 {
            0 => *digit,
            _ => digit * 2 / 10 + digit * 2 % 10,
        });
        // The first digit says what kind of card it is, and there are none with these.
        (13..=19).contains(&digits.len()) && !matches!(digits[0], 0 | 1 | 7..) && sum.sum::<u32>().is_multiple_of(10)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_need_no_model() {
        for key in ["Visa: 4111 1111 1111 1111, until 04/29", "5555-5555-5555-4444", "password: hunter22"] {
            assert!(looks_like_one(key), "{key}");
        }
        for plain in
            ["4111 1111 1111 1112", "Order 1234567890123", "Phone: 22 33 44 55", "The password is on the router"]
        {
            assert!(!looks_like_one(plain), "{plain}");
        }
    }

    #[test]
    fn a_text_is_read_line_by_line() {
        let long = "word ".repeat(200);
        let text = format!("## Heading\n\n- One\n---\n{long}\nTwo");
        let parts: Vec<&str> = parts(&text).collect();
        assert_eq!(parts.len(), 4);
        assert_eq!((parts[0], parts[3]), ("- One", "Two"));
        assert!(parts[1].len() <= LONGEST && parts[1].ends_with("word") && parts[2].starts_with("word"));
    }
}
