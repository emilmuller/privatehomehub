//! What rows of the databases rest on. The wiki keeps the sources, and the database notes beside a row which of them say it.

use std::collections::{BTreeSet, HashSet};

use hub_home::Rests;
use jiff::{
    Timestamp,
    civil::{Date, date},
    tz::TimeZone,
};
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    Cite, Evidence, Result, Sight, Wiki,
    check::{Ground, says_quote, unknown_number},
    refused, sources,
};

/// Whoever says “next Friday” or “last summer” means a day that is not far from when they said it.
const DAYS_AROUND: i32 = 400;

/// Sources with their words, for whoever is about to write rows that rest on them.
#[derive(Debug, Default)]
pub struct Grounds {
    /// What to note beside the rows.
    pub rests_on: Vec<Rests>,
    says: Vec<(String, Option<Date>)>,
}

impl Grounds {
    /// Whether the sources have every number and day of these values, as far as a program can tell. The error is for whoever
    /// wrote them.
    pub fn prove<'a>(&self, values: impl IntoIterator<Item = &'a Value>) -> Result<(), String> {
        let amounts: HashSet<String> = self.says.iter().flat_map(|(says, _)| amounts_in(says)).collect();
        values.into_iter().try_for_each(|value| self.prove_one(value, &amounts))
    }

    /// Which of these a row is from, if many rows were written at once: those whose words have its numbers and days, and
    /// only as many of them as it takes. All of them if no program can tell.
    pub fn of_row(&self, row: &Map<String, Value>) -> Vec<Rests> {
        let mut left: BTreeSet<&String> = row.keys().collect();
        let mut picked: Vec<&Rests> = Vec::new();
        loop {
            let told = |rests: &Rests| -> Vec<&String> {
                let amounts = amounts_in(&rests.quote);
                left.iter().filter(|name| tells(&rests.quote, &amounts, &row[**name])).copied().collect()
            };
            let best = self.rests_on.iter().map(|rests| (told(rests), rests)).rev().max_by_key(|(told, _)| told.len());
            match best {
                Some((told, rests)) if !told.is_empty() => {
                    left.retain(|name| !told.contains(name));
                    picked.push(rests);
                }
                _ if picked.is_empty() => return self.rests_on.clone(),
                _ => return picked.into_iter().cloned().collect(),
            }
        }
    }

    fn prove_one(&self, value: &Value, amounts: &HashSet<String>) -> Result<(), String> {
        let missing = |what: &str| Err(format!("{what} is in none of the sources. Write only what they say"));
        match value {
            // What a column says that nobody has filled in.
            Value::Number(number) if matches!(number.as_u64(), Some(0 | 1)) => Ok(()),
            Value::Number(number) => {
                let number = number.to_string();
                let is_there = written(&number).iter().any(|number| amounts.contains(number));
                if is_there { Ok(()) } else { missing(&number) }
            }
            Value::String(text) if text.parse::<Uuid>().is_ok() => Ok(()),
            Value::String(text) => match day_in(text) {
                Some(day) if self.has_day(day) => Ok(()),
                Some(_) => missing(text),
                None => match unknown_number(text, &self.grounds()) {
                    Some(number) => missing(&number),
                    None => Ok(()),
                },
            },
            Value::Array(all) => all.iter().try_for_each(|value| self.prove_one(value, amounts)),
            Value::Null | Value::Bool(_) | Value::Object(_) => Ok(()),
        }
    }

    fn grounds(&self) -> Vec<Ground<'_>> {
        let all = self.rests_on.iter().zip(&self.says);
        all.map(|(rests, (says, on))| Ground { says, quote: &rests.quote, on: *on }).collect()
    }

    fn has_day(&self, day: Date) -> bool {
        let is_within = |days: i32, on: &Date| on.until(day).is_ok_and(|span| span.get_days().abs() <= days);
        self.says.iter().filter_map(|(_, on)| on.as_ref()).any(|on| is_within(DAYS_AROUND, on))
            || unknown_number(&day.to_string(), &self.grounds()).is_none()
            // The day on which a row is made.
            || is_within(1, &TimeZone::UTC.to_datetime(Timestamp::now()).date())
    }
}

/// Whether these words have a number or a day that is a value of a row.
fn tells(quote: &str, amounts: &HashSet<String>, value: &Value) -> bool {
    match value {
        Value::Number(number) => written(&number.to_string()).iter().any(|number| amounts.contains(number)),
        Value::String(text) if text.contains(|letter: char| letter.is_ascii_digit()) => {
            let text = day_in(text).map_or_else(|| text.clone(), |day| day.to_string());
            unknown_number(&text, &[Ground { says: quote, quote, on: None }]).is_none()
        }
        _ => false,
    }
}

/// How people can have written a number, without what separates its digits.
fn written(number: &str) -> [String; 3] {
    let (whole, rest) = number.split_once('.').unwrap_or((number, ""));
    let (whole, rest) = (whole.trim_start_matches('-'), rest.trim_end_matches('0'));
    [rest.to_owned(), format!("{rest}0"), format!("{rest}00")].map(|rest| format!("{whole}{rest}"))
}

/// A day, or a moment on that day, the way the database writes it.
fn day_in(text: &str) -> Option<Date> {
    let (day, rest) = text.split_at_checked(10)?;
    let is_a_moment = rest.is_empty() || rest.starts_with('T') && rest[1..].starts_with(|c: char| c.is_ascii_digit());
    let day = is_a_moment.then(|| day.parse::<Date>().ok()).flatten()?;
    (day >= date(1000, 1, 1)).then_some(day)
}

/// The digits of every number in a text, however people separate them: `13 850,50` is there as `1385050`, `13850` and also
/// as `13`, because nobody can tell what the separators mean.
fn amounts_in(text: &str) -> HashSet<String> {
    const SEPARATORS: [char; 7] = [' ', '\u{a0}', '\u{202f}', '.', ',', '\'', '’'];
    let mut amounts = HashSet::new();
    let mut add = |groups: &mut Vec<String>| {
        for from in 0..groups.len() {
            for to in from + 1..=groups.len().min(from + 5) {
                let number = groups[from..to].concat();
                let short = number.trim_start_matches('0');
                amounts.insert(if short.is_empty() { "0".to_owned() } else { short.to_owned() });
            }
        }
        groups.clear();
    };
    let (mut groups, mut digits, mut gap) = (Vec::<String>::new(), String::new(), 0);
    for letter in text.chars().chain(['\n']) {
        if letter.is_ascii_digit() {
            if gap > 1 {
                add(&mut groups);
            }
            (digits, gap) = (digits + letter.encode_utf8(&mut [0; 4]), 0);
            continue;
        }
        if !digits.is_empty() {
            groups.push(std::mem::take(&mut digits));
        }
        gap = if SEPARATORS.contains(&letter) { gap + 1 } else { 2 };
    }
    add(&mut groups);
    amounts
}

impl Wiki {
    /// Finds what rows are to rest on, and keeps it. The sources have to say the words that are quoted. For a `strict`
    /// writer whom nobody watches, what somebody from outside wrote does not count.
    pub async fn grounds(&self, cites: &[Cite], private: bool, strict: bool, zone: &TimeZone) -> Result<Grounds> {
        let sight = if private { Sight::All } else { Sight::Open };
        let mut grounds = Grounds::default();
        for cite in cites {
            let known = self.evidence(&cite.evidence, sight).await?;
            if strict && known.source.outside {
                return Err(refused("Someone from outside wrote this, so it can only stand on a page that says so"));
            }
            says_quote(&Ground { says: &known.says, quote: &cite.quote, on: None }).map_err(refused)?;
            let id = match known.is_there {
                true => known.source.id,
                false => sources::add(&mut *self.pool.acquire().await?, &known.source).await?,
            };
            let on = known.source.said_at.map(SqlTimestamp::to_jiff).map(|at| zone.to_datetime(at).date());
            grounds.rests_on.push(Rests { source: id, quote: cite.quote.trim().to_owned() });
            grounds.says.push((known.says, on));
        }
        Ok(grounds)
    }

    /// What these lines of a page rest on, for whoever makes rows of them. What a person wrote on a page stays there.
    pub async fn cites_of(&self, page: Uuid, numbers: &[u32], sight: Sight) -> Result<Vec<Cite>> {
        let lines = self.seen(self.lines_of(page, None).await?, sight, false).await?.lines;
        let mut cites: Vec<Cite> = Vec::new();
        for number in numbers {
            let line = lines.iter().find(|line| line.number.cast_unsigned() == *number && !line.about);
            let line = line.ok_or_else(|| refused(format!("The page has no line {number}")))?;
            if line.by_person.is_some() {
                return Err(refused(format!("A person wrote line {number}, so it stays on the page")));
            }
            for cite in line.cites.iter() {
                let cite = Cite { evidence: Evidence::Source(cite.source), quote: cite.quote.clone() };
                if !cites.contains(&cite) {
                    cites.push(cite);
                }
            }
        }
        Ok(cites)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn grounds(says: &str, on: Option<Date>) -> Grounds {
        let rests_on = vec![Rests { source: Uuid::nil(), quote: says.to_owned() }];
        Grounds { rests_on, says: vec![(says.to_owned(), on)] }
    }

    #[test]
    fn a_row_has_no_other_numbers_than_its_source() {
        let bill = grounds(
            "Service of the boiler, 14 October 2025. Total: 13 850,50 kr, of that 2.770,10 kr tax, 90 minutes",
            None,
        );
        for value in [json!(13850.5), json!(13850.50), json!("Boiler"), json!(90), json!(-90), json!("2025-10-14")] {
            assert_eq!(bill.prove([&value]), Ok(()), "{value}");
        }
        for value in [json!(13851), json!(138), json!("2025-11-13"), json!("91 minutes"), json!([90, 4])] {
            assert!(bill.prove([&value]).is_err(), "{value}");
        }
        assert_eq!(bill.prove([&json!(true), &json!(null), &json!(Uuid::now_v7().to_string())]), Ok(()));
        assert!(bill.prove([&json!(2770.1), &json!(2770)]).is_ok());
    }

    #[test]
    fn each_of_many_rows_is_from_what_says_it() {
        let quotes = ["Serviced on 14 October 2025 for 2 500 kr", "Serviced on 3 May 2024", "It cost 2.300 kr then"];
        let rests_on = quotes.map(|quote| Rests { source: Uuid::now_v7(), quote: quote.to_owned() });
        let says = quotes.map(|quote| (quote.to_owned(), None));
        let grounds = Grounds { rests_on: rests_on.to_vec(), says: says.to_vec() };
        let of = |row: Value| -> Vec<Rests> { grounds.of_row(row.as_object().unwrap()) };
        assert_eq!(of(json!({ "day": "2025-10-14", "paid": 2500, "what": "Service" })), rests_on[..1]);
        assert_eq!(of(json!({ "day": "2024-05-03", "paid": 2300.0 })), rests_on[1..]);
        assert_eq!(of(json!({ "what": "Service" })), rests_on);
    }

    #[test]
    fn a_day_can_be_said_in_words() {
        let said = grounds("The boiler was serviced last Tuesday", Some(date(2026, 5, 7)));
        assert_eq!(said.prove([&json!("2026-05-05"), &json!("2026-05-05T07:00:00+00:00")]), Ok(()));
        assert!(said.prove([&json!("2021-05-05")]).is_err());
    }
}
