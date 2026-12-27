//! Reading and writing vCards, the files that phones and other services keep contacts in (RFC 6350 and the versions
//! before it).

use std::fmt::Write;

use calcard::{
    Entry, Parser,
    vcard::{VCard, VCardEntry, VCardParameterName, VCardProperty, VCardValue},
};
use data_encoding::{BASE64, BASE64_MIME_PERMISSIVE};
use hub_protocol::{Audience, clean_name, contacts::Is};
use jiff::civil::Date;

use crate::{Contact, Way, Ways};

/// Somebody in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub contact: Contact,
    /// A picture of any kind, as it is in the file.
    pub photo: Option<Vec<u8>>,
}

/// Everybody in the file who has a name or can be reached.
pub fn read(text: &str, audience: Audience) -> Vec<Card> {
    let mut parser = Parser::new(text);
    let mut found = Vec::new();
    loop {
        match parser.entry() {
            Entry::VCard(card) => {
                found.extend(contact(&card, audience).map(|contact| Card { contact, photo: photo(&card) }))
            }
            Entry::Eof => return found,
            _ => {}
        }
    }
}

fn contact(card: &VCard, audience: Audience) -> Option<Contact> {
    let all = |property: VCardProperty| card.entries.iter().filter(move |entry| entry.name == property);
    let first = |property| all(property).map(text).find(|text| !text.is_empty()).unwrap_or_default();
    let ways = |property| all(property).map(|entry| way(card, entry, text(entry))).collect();
    let addresses = all(VCardProperty::Adr).map(|entry| way(card, entry, address(entry))).collect();
    let mut ways = Ways {
        phones: ways(VCardProperty::Tel),
        emails: ways(VCardProperty::Email),
        addresses,
        links: ways(VCardProperty::Url),
    };
    for phone in &mut ways.phones {
        // Newer files have a link there.
        phone.value = phone.value.trim_start_matches("tel:").to_owned();
    }
    let ways = ways.clean();
    let (company, title, note) = (first(VCardProperty::Org), first(VCardProperty::Title), first(VCardProperty::Note));
    let reach = [&ways.emails, &ways.phones].into_iter().flatten().map(|way| way.value.clone()).next();
    let is = if is_organization(card, &company) { Is::Organization } else { Is::Person };
    let names = [first(VCardProperty::Fn), full_name(card), company.clone(), reach.unwrap_or_default()];
    let name = names.iter().find_map(|name| clean_name(&name.chars().take(80).collect::<String>()).ok())?;
    let work = [title, company].into_iter().filter(|words| !words.is_empty() && *words != name);
    let work = work.collect::<Vec<_>>().join(", ");
    let about = [work, note].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join("\n");
    let hours = all(VCardProperty::Other(HOURS.into())).map(text).collect::<Vec<_>>().join("\n");
    let birthday = all(VCardProperty::Bday).find_map(birthday);
    Some(Contact { audience, is, name, about, birthday, hours, ways, ..Contact::new() }.clean())
}

/// There is no word in the standard for when somebody is open.
const HOURS: &str = "X-OPENING-HOURS";

/// Newer files say so, and so do those of Apple. In others, an organization is a card with nothing but its name.
fn is_organization(card: &VCard, company: &str) -> bool {
    let says = |property: VCardProperty, words: [&str; 2]| {
        let mut said = card.entries.iter().filter(|entry| entry.name == property).map(text);
        said.any(|text| words.iter().any(|word| text.eq_ignore_ascii_case(word)))
    };
    let own = full_name(card);
    says(VCardProperty::Kind, ["org", "organization"])
        || says(VCardProperty::Other("X-ABShowAs".into()), ["COMPANY", "COMPANY"])
        || (!company.is_empty() && (own.is_empty() || own == company))
}

/// Only what is in the file itself. Nobody else needs to know that somebody opens it.
fn photo(card: &VCard) -> Option<Vec<u8>> {
    let photos = card.entries.iter().filter(|entry| entry.name == VCardProperty::Photo);
    let mut values = photos.flat_map(|entry| &entry.values);
    values.find_map(|value| match value {
        VCardValue::Binary(photo) => Some(photo.data.clone()),
        value => {
            let text = value.as_text()?;
            let text = text.split_once("base64,").map_or(text, |(_, rest)| rest);
            BASE64_MIME_PERMISSIVE.decode(text.trim().as_bytes()).ok().filter(|photo| !photo.is_empty())
        }
    })
}

/// The parts of a value that say something, one after the other.
fn parts(entry: &VCardEntry) -> impl Iterator<Item = String> + '_ {
    let all = entry.values.iter().flat_map(|value| match value {
        VCardValue::Component(parts) => parts.clone(),
        value => value.as_text().map(str::to_owned).into_iter().collect(),
    });
    all.map(|part| part.trim().to_owned()).filter(|part| !part.is_empty())
}

fn text(entry: &VCardEntry) -> String {
    parts(entry).collect::<Vec<_>>().join(", ")
}

/// The family name comes first in the file.
fn full_name(card: &VCard) -> String {
    let Some(entry) = card.entries.iter().find(|entry| entry.name == VCardProperty::N) else { return String::new() };
    let part = |at: usize| match entry.values.get(at) {
        Some(VCardValue::Component(parts)) => parts.join(" "),
        Some(value) => value.as_text().unwrap_or_default().to_owned(),
        None => String::new(),
    };
    [part(1), part(2), part(0)].into_iter().filter(|part| !part.trim().is_empty()).collect::<Vec<_>>().join(" ")
}

/// Street, postal code and town, and country, without the box and the floor, which nobody fills in.
fn address(entry: &VCardEntry) -> String {
    let part = |at: usize| match entry.values.get(at) {
        Some(VCardValue::Component(parts)) => parts.join(", "),
        Some(value) => value.as_text().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "),
        None => String::new(),
    };
    let join = |parts: &[String], by: &str| {
        parts.iter().map(|part| part.trim()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(by)
    };
    let town = join(&[part(5), part(3)], " ");
    join(&[part(0), part(2), part(1), town, part(4), part(6)], ", ")
}

/// A label that somebody made up is a line of its own that belongs to the same group.
fn way(card: &VCard, entry: &VCardEntry, value: String) -> Way {
    let is_label = |other: &&VCardEntry| {
        let is_named = matches!(&other.name, VCardProperty::Other(name) if name.eq_ignore_ascii_case("X-ABLabel"));
        is_named && other.group.is_some() && other.group == entry.group
    };
    let own = card.entries.iter().find(is_label).map(text);
    // Apple writes those that it knows like _$!<Home>!$_.
    let own = own.map(|label| label.trim_start_matches("_$!<").trim_end_matches(">!$_").to_owned());
    let label = own.filter(|label| !label.is_empty()).or_else(|| kind(entry)).unwrap_or_default();
    Way { label, value }
}

/// What the file says about a number, as far as it tells it from the others.
fn kind(entry: &VCardEntry) -> Option<String> {
    let types = entry.params.iter().filter(|param| param.name == VCardParameterName::Type);
    let types: Vec<String> = types.filter_map(|param| Some(param.value.as_text()?.to_lowercase())).collect();
    let words = [("cell", "Mobile"), ("mobile", "Mobile"), ("work", "Work"), ("home", "Home"), ("fax", "Fax")];
    words.into_iter().find(|(name, _)| types.iter().any(|known| known == name)).map(|(_, word)| word.to_owned())
}

/// Only with the year, because the calendar counts from there.
fn birthday(entry: &VCardEntry) -> Option<Date> {
    entry.values.iter().find_map(|value| match value {
        VCardValue::PartialDateTime(day) => {
            let day = Date::new(i16::try_from(day.year?).ok()?, day.month?.cast_signed(), day.day?.cast_signed());
            // Phones write this year if somebody left it open.
            day.ok().filter(|day| day.year() > 1604)
        }
        value => value.as_text()?.get(..10)?.parse().ok(),
    })
}

/// A file that phones and other services can read. Version 3.0 is the one that all of them know.
pub fn write(cards: &[Card]) -> String {
    let mut file = String::new();
    for Card { contact, photo } in cards {
        let name = escaped(&contact.name);
        // Without the parts of the name, some of them say that a card is broken.
        let _ = write!(file, "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{}\r\nFN:{name}\r\nN:;{name};;;\r\n", contact.id);
        if contact.is == Is::Organization {
            let _ = write!(file, "ORG:{name}\r\nX-ABShowAs:COMPANY\r\n");
        }
        for line in contact.hours.lines() {
            let _ = write!(file, "{HOURS}:{}\r\n", escaped(line));
        }
        if !contact.about.is_empty() {
            let _ = write!(file, "NOTE:{}\r\n", escaped(&contact.about));
        }
        if let Some(day) = contact.birthday {
            let _ = write!(file, "BDAY;VALUE=date:{day}\r\n");
        }
        let Ways { phones, emails, addresses, links } = &contact.ways;
        let kinds = [("TEL", phones), ("EMAIL", emails), ("ADR", addresses), ("URL", links)];
        let all = kinds.into_iter().flat_map(|(property, ways)| ways.iter().map(move |way| (property, way)));
        for (index, (property, way)) in all.enumerate() {
            let value = escaped(&way.value);
            // The street is the third of seven parts, and what people wrote on one line stays in one.
            let value = if property == "ADR" { format!(";;{value};;;;") } else { value };
            let known = match way.label.to_lowercase().as_str() {
                "mobile" => Some("CELL"),
                "work" => Some("WORK"),
                "home" => Some("HOME"),
                "fax" => Some("FAX"),
                _ => None,
            };
            let _ = match known {
                Some(kind) => write!(file, "{property};TYPE={kind}:{value}\r\n"),
                None if way.label.is_empty() => write!(file, "{property}:{value}\r\n"),
                None => {
                    let label = escaped(&way.label);
                    write!(file, "item{index}.{property}:{value}\r\nitem{index}.X-ABLabel:{label}\r\n")
                }
            };
        }
        if let Some(photo) = photo {
            let kind = if photo.starts_with(b"\x89PNG") { "PNG" } else { "JPEG" };
            let _ = write!(file, "PHOTO;ENCODING=b;TYPE={kind}:");
            // A long line goes on in the next one, behind a space.
            for part in BASE64.encode(photo).as_bytes().chunks(74) {
                let _ = write!(file, "\r\n {}", String::from_utf8_lossy(part));
            }
            file.push_str("\r\n");
        }
        file.push_str("END:VCARD\r\n");
    }
    file
}

/// Nothing that somebody wrote can end the line it is on.
fn escaped(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.replace('\\', "\\\\").replace(',', "\\,").replace(';', "\\;").replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARDS: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Lund;Kari;;Dr.;\r\nFN:Kari Lund\r\nORG:Sentrum Tannklinikk;\r\n\
        TITLE:Dentist\r\nitem1.TEL;type=pref:+47 22 33 44 55\r\nitem1.X-ABLabel:Reception\r\n\
        TEL;type=CELL;type=VOICE:900 11 222\r\nEMAIL;type=INTERNET;type=WORK:post@clinic.example\r\n\
        ADR;type=WORK:;;Storgata 5;Oslo;;0155;Norway\r\nURL:https://clinic.example\r\n\
        PHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQSkZJRg==\r\nNOTE:Closed on Fridays\\, and in July\r\nEND:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Grandma\r\nBDAY:19480317\r\nTEL;VALUE=uri;TYPE=\"voice,home\":tel:+47-55-55-55-55\r\n\
        END:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:=C3=98deg=C3=A5rd;Per\r\n\
        BDAY:1604-05-17\r\nEND:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:3.0\r\nNOTE:nobody\r\nEND:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:3.0\r\nN:;;;;\r\nFN:Bakke School\r\nORG:Bakke School;\r\nX-ABShowAs:COMPANY\r\n\
        X-OPENING-HOURS:Mon–Fri 08:00–16:00\r\nBDAY:1910-01-01\r\nEND:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Rapid Plumbing\r\nN:;Rapid Plumbing;;;\r\nORG:Rapid Plumbing\r\nEND:VCARD\r\n";

    #[test]
    fn it_reads_what_phones_write() {
        let way = |label: &str, value: &str| Way { label: label.into(), value: value.into() };
        let found = read(CARDS, Audience::Home);
        assert_eq!(
            found.iter().map(|one| one.contact.name.as_str()).collect::<Vec<_>>(),
            ["Kari Lund", "Grandma", "Per Ødegård", "Bakke School", "Rapid Plumbing"]
        );
        assert_eq!((found[0].photo.as_deref(), &found[1].photo), (Some(&b"\xff\xd8\xff\xe0\0\x10JFIF"[..]), &None));
        let found: Vec<Contact> = found.into_iter().map(|card| card.contact).collect();
        let [kari, grandma, per, school, plumber] = &found[..] else { unreachable!() };
        assert_eq!(
            [kari, grandma, per, school, plumber].map(|one| one.is.is_person()),
            [true, true, true, false, false]
        );
        assert_eq!((school.hours.as_str(), school.birthday, school.about.as_str()), ("Mon–Fri 08:00–16:00", None, ""));
        assert_eq!(kari.about, "Dentist, Sentrum Tannklinikk\nClosed on Fridays, and in July");
        assert_eq!(kari.ways.phones, [way("Reception", "+47 22 33 44 55"), way("Mobile", "900 11 222")]);
        assert_eq!(kari.ways.emails, [way("Work", "post@clinic.example")]);
        assert_eq!(kari.ways.addresses, [way("Work", "Storgata 5, 0155 Oslo, Norway")]);
        assert_eq!(kari.ways.links, [way("", "https://clinic.example")]);
        assert_eq!((grandma.birthday, per.birthday), (Some(jiff::civil::date(1948, 3, 17)), None));
        assert_eq!(grandma.ways.phones, [way("Home", "+47-55-55-55-55")]);
        assert!(read("no cards at all", Audience::Home).is_empty());
    }

    #[test]
    fn what_it_writes_reads_the_same() {
        let mut all = read(CARDS, Audience::Home);
        all[1].photo =
            Some(b"\x89PNG and more than one line of it, because pictures are never as short as this".to_vec());
        all[1].contact.about = "Likes tea; no sugar\\milk\nEND:VCARD".into();
        all[3].contact.hours = "Mon–Fri 08:00–16:00\nSat 10:00–14:00; not in July".into();
        let mut again = read(&write(&all), Audience::Home);
        assert_eq!(again.len(), all.len());
        again.iter_mut().zip(&all).for_each(|(again, one)| again.contact.id = one.contact.id);
        assert_eq!(again, all);
    }
}
