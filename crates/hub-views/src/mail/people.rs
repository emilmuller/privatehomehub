//! Who wrote a mail and who got it, the way people call each other.

use hub_protocol::mail::{AboutAddress, Answer, Guest, Party};
use hub_words::{listed, many};
use jiff::{Timestamp, ZonedDateTime};

/// Only the first name, where there is little room and it is clear who is meant.
pub fn first_name(party: &Party) -> &str {
    let name = party.called();
    // Nobody is called "The", and companies have names of several words.
    let is_person = name.split_whitespace().count() == 2 && !name.contains('@');
    if is_person { name.split_whitespace().next().unwrap_or(name) } else { name }
}

pub fn is_mine(party: &Party, mine: &[String]) -> bool {
    mine.iter().any(|address| address.eq_ignore_ascii_case(&party.address))
}

/// Who is in a conversation: the whole name if it is one, or the first names if there are more. `mine` are the
/// addresses of whoever looks at it.
pub fn people(people: &[Party], mine: &[String]) -> String {
    let (me, others): (Vec<&Party>, Vec<&Party>) = people.iter().partition(|party| is_mine(party, mine));
    match (others.as_slice(), me.is_empty()) {
        ([], _) => "You".into(),
        ([one], true) => one.called().to_owned(),
        (many, is_without_me) => {
            let mut names: Vec<&str> = Vec::new();
            for name in many.iter().map(|party| first_name(party)) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            if !is_without_me {
                names.push("you");
            }
            listed(&names)
        }
    }
}

/// Who else is invited, and what they said, such as `3 guests: 2 yes and 1 maybe`.
pub fn guests(guests: &[Guest]) -> String {
    let all = many(guests.len(), "guest", "guests");
    let said = Answer::ALL.map(|answer| (guests.iter().filter(|guest| guest.answer == Some(answer)).count(), answer));
    let said: Vec<String> = said
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, answer)| format!("{count} {}", answer.name().to_lowercase()))
        .collect();
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    if said.is_empty() { all } else { format!("{all}: {}", listed(&said)) }
}

/// Who a mail went to, such as `to you, Mia and 2 others`.
pub fn receivers(to: &[Party], cc: &[Party], mine: &[String]) -> String {
    const SHOWN: usize = 3;
    let all: Vec<&Party> = to.iter().chain(cc).collect();
    let mut names: Vec<&str> = all.iter().filter(|party| is_mine(party, mine)).take(1).map(|_| "you").collect();
    names.extend(all.iter().filter(|party| !is_mine(party, mine)).map(|party| first_name(party)));
    if names.is_empty() {
        return String::new();
    }
    let more = names.len().saturating_sub(SHOWN);
    let others = format!("{more} others");
    if more > 1 {
        names.truncate(SHOWN);
        names.push(&others);
    }
    format!("to {}", listed(&names))
}

/// What somebody typed or pasted where receivers go: `Mia Berg <mia@example.com>, leo@example.com`. What cannot be an
/// address stays behind.
pub fn parties(text: &str) -> (Vec<Party>, String) {
    let mut found = Vec::new();
    let mut left = Vec::new();
    for part in text.split([',', ';', '\n']).map(str::trim).filter(|part| !part.is_empty()) {
        let (name, address) = match part.rsplit_once('<') {
            Some((name, address)) => (name.trim().trim_matches('"'), address.trim_end_matches('>').trim()),
            None => ("", part),
        };
        if is_address(address) {
            found.push(Party::new(name, address));
        } else {
            left.push(part);
        }
    }
    (found, left.join(", "))
}

fn is_address(text: &str) -> bool {
    let has_ends = text.split_once('@').is_some_and(|(name, home)| !name.is_empty() && home.contains('.'));
    has_ends && !text.contains(char::is_whitespace) && !text.ends_with('.') && text.matches('@').count() == 1
}

/// How much there has been with them, such as `24 emails from them, 3 from you, since May 2024`.
pub fn between(about: &AboutAddress, now: &ZonedDateTime) -> String {
    let AboutAddress { heard, written, .. } = *about;
    let count = |count: u32| many(count as usize, "email", "emails");
    let month = |at: Timestamp| at.to_zoned_datetime(now.time_zone().clone()).strftime("%B %Y").to_string();
    let since = || {
        let first = about.first_at.map(month).filter(|first| *first != month(now.timestamp()));
        first.map(|first| format!(", since {first}")).unwrap_or_default()
    };
    match (heard, written) {
        (0, 0) => "No emails with this address yet".into(),
        (1, 0) => "First email from this address".into(),
        (heard, 0) => format!("{} from them, none from you{}", count(heard), since()),
        (0, written) => format!("{} from you, none from them{}", count(written), since()),
        (heard, written) => format!("{} from them, {written} from you{}", count(heard), since()),
    }
}

/// A search for everything from and to them.
pub fn all_with(party: &Party) -> String {
    match &party.known {
        Some(known) => format!("with:\"{}\"", known.name),
        None => format!("with:{}", party.address),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::contacts::Known;
    use uuid::Uuid;

    use super::*;

    fn party(name: &str, address: &str) -> Party {
        Party::new(name, address)
    }

    #[test]
    fn people_are_called_the_way_others_call_them() {
        let mine = ["kim@example.com".to_owned()];
        let (kim, mia) = (party("Kim Berg", "Kim@example.com"), party("Mia Holm", "mia@example.com"));
        let school = party("Hill Road School", "office@school.example");
        assert_eq!(people(std::slice::from_ref(&mia), &mine), "Mia Holm");
        assert_eq!(people(&[kim.clone(), mia.clone()], &mine), "Mia and you");
        assert_eq!(people(&[school.clone(), mia.clone()], &mine), "Hill Road School and Mia");
        assert_eq!(people(std::slice::from_ref(&kim), &mine), "You");
        assert_eq!(
            receivers(&[mia.clone(), kim.clone()], &[school.clone()], &mine),
            "to you, Mia and Hill Road School"
        );
        let many: Vec<_> = (0..6).map(|at| party("", &format!("p{at}@example.com"))).collect();
        assert_eq!(receivers(&many, &[], &mine), "to p0@example.com, p1@example.com, p2@example.com and 3 others");
    }

    #[test]
    fn guests_are_counted_by_what_they_said() {
        let guest = |answer| Guest { party: party("Mia", "mia@example.com"), answer };
        let (yes, no) = (Some(Answer::Yes), Some(Answer::No));
        assert_eq!(guests(&[guest(None)]), "1 guest");
        assert_eq!(guests(&[guest(yes), guest(no), guest(None), guest(yes)]), "4 guests: 2 yes and 1 no");
    }

    #[test]
    fn addresses_can_be_typed_and_pasted() {
        let (found, left) = parties("Mia Berg <mia@example.com>; leo@example.com, grandma");
        assert_eq!(found, [party("Mia Berg", "mia@example.com"), party("", "leo@example.com")]);
        assert_eq!(left, "grandma");
        assert!(parties("mia@home").0.is_empty() && parties("a b@example.com").0.is_empty());
    }

    #[test]
    fn it_says_how_much_there_has_been() {
        let about = |heard, written| AboutAddress {
            heard,
            written,
            first_at: Some("2024-05-03T12:00:00Z".parse().unwrap()),
            ..AboutAddress::default()
        };
        let now = "2027-01-12T10:00[Europe/Oslo]".parse().unwrap();
        let said = |about: &AboutAddress| between(about, &now);
        assert_eq!(said(&AboutAddress::default()), "No emails with this address yet");
        assert_eq!(said(&about(1, 0)), "First email from this address");
        assert_eq!(said(&about(24, 3)), "24 emails from them, 3 from you, since May 2024");
        assert_eq!(said(&about(2, 0)), "2 emails from them, none from you, since May 2024");
        assert_eq!(said(&about(0, 1)), "1 email from you, none from them, since May 2024");
    }

    #[test]
    fn a_search_finds_all_addresses_of_somebody() {
        let party = Party::new("Rose Berg", "rose@bergs.example");
        assert_eq!(all_with(&party), "with:rose@bergs.example");
        let known =
            Known { id: Uuid::nil(), name: "Mormor Rose".into(), relation: "grandmother".into(), lives_here: false };
        assert_eq!(all_with(&Party { known: Some(known), ..party }), "with:\"Mormor Rose\"");
    }
}
