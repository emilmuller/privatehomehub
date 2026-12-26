//! Whether an address belongs to a company itself or to a person who works there. Whoever writes to Nora at work wants to
//! see Nora, and not what everybody else there looks like too.

use hub_sites::{is_for_everybody, name};
use unicode_normalization::UnicodeNormalization;

/// Beginnings of addresses that many people read, or nobody.
const FOR_ALL: [&str; 42] = [
    "account",
    "admin",
    "alert",
    "auto",
    "billing",
    "booking",
    "bounce",
    "contact",
    "customer",
    "do-not-reply",
    "donotreply",
    "faktura",
    "feedback",
    "hei",
    "hello",
    "help",
    "hilfe",
    "info",
    "invoice",
    "kontakt",
    "kunde",
    "mail",
    "marketing",
    "member",
    "news",
    "no-reply",
    "noreply",
    "notification",
    "notify",
    "order",
    "ordre",
    "post",
    "reservation",
    "resepsjon",
    "salg",
    "sales",
    "service",
    "support",
    "team",
    "update",
    "varsel",
    "welcome",
];

/// In small letters, without what is above or below them.
fn plain(text: &str) -> String {
    let bare = text.nfd().filter(|letter| !unicode_normalization::char::is_combining_mark(*letter));
    bare.collect::<String>().to_lowercase().replace('ø', "o").replace('æ', "ae").replace('ß', "ss")
}

fn words(text: &str) -> Vec<String> {
    plain(text)
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether what is before the @ is made of somebody's names, such as `nora.berg`, `nberg` or `nora` for Nora Berg.
fn is_named_after(local: &str, called: &[String]) -> bool {
    let parts = words(local);
    let (Some(first), Some(last), Some(begins)) = (called.first(), called.last(), parts.first()) else { return false };
    let whole: String = parts.concat();
    let initial = first.chars().next().map(String::from).unwrap_or_default();
    begins == first
        || whole == initial
        || whole.starts_with(&format!("{first}{last}"))
        || called.len() > 1 && (whole == format!("{initial}{last}") || whole == format!("{last}{first}"))
}

/// Whether somebody who is called this, and has this email address or website, is a company that has the site to itself.
/// `is_automatic` if a program wrote for them. It says no when it is not clear.
pub fn is_company(called: &str, address: &str, is_automatic: bool) -> bool {
    let (local, site) = match address.rsplit_once('@') {
        Some((local, _)) => (local, hub_sites::site_of_mail(address)),
        None => ("", hub_sites::site(address)),
    };
    let Some(site) = site.filter(|site| !is_for_everybody(site)) else { return false };
    let brand: String = words(name(&hub_sites::readable(&site))).concat();
    let mut called = words(called);
    if called.len() > 1 && called[0] == "the" {
        called.remove(0);
    }
    let begins_with_brand = called.first().is_some_and(|word| word.len() > 2 && brand.contains(word.as_str()));
    if !begins_with_brand && is_named_after(local, &called) {
        return false;
    }
    let has_brand = match local.is_empty() {
        // Families have websites too, and nothing before an @ says that this is one of them.
        true => called.concat().contains(&brand) && called.last() != Some(&brand),
        false => {
            let is_most = |word: &String| brand.contains(word.as_str()) && word.len() * 2 > brand.len();
            called.concat().contains(&brand) || called.iter().any(is_most)
        }
    };
    let local = plain(local);
    let is_for_all = FOR_ALL.iter().any(|word| local.starts_with(word)) || local.contains("reply");
    begins_with_brand || has_brand && !brand.is_empty() || is_for_all || is_automatic
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companies_are_told_from_the_people_who_work_there() {
        for (called, address) in [
            ("Fjell Sushi Sandnes", "sandnes@fjellsushi.no"),
            ("Bølgen Service", "kontakt@bolgen-hvitevarer.no"),
            ("GitHub", "noreply@github.com"),
            ("Kari Holm", "notifications@github.com"),
            ("Dekk1 AS - trygt og enkelt", "ordre@dekk1.no"),
            ("Posten", "posten@posten.no"),
            ("", "no-reply@shop.example"),
            ("Tannlege Berg", "https://www.tannlegeberg.no/time"),
            ("The Slow Kitchen", "https://slowkitchen.example"),
            ("The Railway", "https://railway.example"),
            ("Hotel Fjell", "booking.oslo@fjell.example"),
            ("Hotel Fjell", "oslo@fjell.example"),
            ("Your Fjell Team", "oslo@fjell-home.example"),
            ("Blåkors", "leder@xn--blkors-jua.no"),
        ] {
            assert!(is_company(called, address, false), "{called} {address}");
        }
        for (called, address) in [
            ("Nora Berg", "nora.berg@clinic.example"),
            ("Nora Berg", "nberg@clinic.example"),
            ("Åse Ødegård", "ase@clinic.example"),
            ("Kari Holm", "kari@holm.no"),
            ("Kari Holm", "kari@gmail.com"),
            ("Info", "info@gmail.com"),
            ("Ola Nordmann", "x71@clinic.example"),
            ("Nora Berg", "https://clinic.example"),
            ("Nora Vik", "https://vikdental.example"),
            ("Nora Vik", "vik@vikdental.example"),
            ("Kari Holm", "https://holm.no"),
            ("Kari Holm", "k@holm.no"),
            ("", "nora@clinic.example"),
        ] {
            assert!(!is_company(called, address, false), "{called} {address}");
        }
        assert!(is_company("Ola Nordmann", "x71@clinic.example", true));
    }
}
