//! Whose site an address leads to, and whether it only looks like another. People who want to trick somebody count on
//! nobody looking closely, so the hub and the apps do.

use std::net::IpAddr;

use unicode_security::confusable_detection::skeleton;

/// The part of a host that somebody owns, such as `example.com` in `caldav.example.com`.
pub fn owned(host: &str) -> Option<&str> {
    // The list knows that `co.uk` is not a name somebody has. It takes numbers for names, though.
    psl::domain_str(host).filter(|_| host.parse::<IpAddr>().is_err())
}

/// The host of an address on the web, in small letters. People may write it without what comes before it.
pub fn host(address: &str) -> Option<String> {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let rest = &rest[..rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len())];
    // Whatever stands before an @ is only there to be read.
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    let host = match rest.strip_prefix('[') {
        Some(numbers) => numbers.split(']').next()?,
        None => rest.split(':').next()?,
    };
    Some(host.trim_end_matches('.').to_lowercase()).filter(|host| !host.is_empty())
}

/// Whose site an address leads to: `example.com` for `https://news.example.com/today`. The host itself if nobody owns a
/// part of it, such as a number.
pub fn site(address: &str) -> Option<String> {
    let host = host(address)?;
    Some(owned(&host).unwrap_or(&host).to_owned())
}

/// Whose site an email address is at.
pub fn site_of_mail(address: &str) -> Option<String> {
    site(address.rsplit_once('@')?.1)
}

/// The part of a site that its owner chose: `example` for `example.co.uk`.
pub fn name(site: &str) -> &str {
    site.split('.').next().unwrap_or_default()
}

/// Whether anybody can have an address at a site, so that the same site does not mean the same people.
pub fn is_for_everybody(site: &str) -> bool {
    const SERVICES: [&str; 27] = [
        "aol",
        "fastmail",
        "gmail",
        "gmx",
        "googlemail",
        "hey",
        "hotmail",
        "icloud",
        "live",
        "mac",
        "mail",
        "me",
        "msn",
        "online",
        "outlook",
        "pm",
        "proton",
        "protonmail",
        "t-online",
        "tuta",
        "tutanota",
        "web",
        "yahoo",
        "yandex",
        "ymail",
        "zoho",
        "comcast",
    ];
    SERVICES.contains(&name(site))
}

/// How people read it. Only for looking at it, because other people may own what reads the same.
pub fn readable(site: &str) -> String {
    idna::domain_to_unicode(site).0
}

/// What is left of a name when everything that looks the same is the same.
fn looks(site: &str) -> String {
    let site = readable(site);
    let name = site.split('.').next().unwrap_or_default();
    // Many letters look like others only when they are small, or only when they are not.
    let first: String = skeleton(&name.to_lowercase()).collect();
    let small = first.to_lowercase().replace('-', "");
    skeleton(&small.replace('i', "l")).collect()
}

/// Whether somebody takes one site for the other, although they belong to different people: `paypa1.com` and
/// `paypal.com`. The same name in another country is no such case.
pub fn are_alike(one: &str, other: &str) -> bool {
    name(one) != name(other) && looks(one) == looks(other)
}

/// The site that the words of a link name, if they look like an address: `bank.example` for `www.bank.example/login`.
pub fn named(words: &str) -> Option<String> {
    let words = words.trim().trim_matches(['<', '>', '(', ')', '“', '”', '"', '.', ',']);
    if words.is_empty() || words.contains(char::is_whitespace) || words.contains('@') {
        return None;
    }
    let is_address = words.contains("://") || words.to_lowercase().starts_with("www.");
    let host = host(words)?;
    let owned = owned(&host)?;
    // `notes.md` is a file, although somebody could own that, and `Node.js` is nothing that anybody could own.
    let ending = host.rsplit('.').next().unwrap_or_default();
    let could_be = psl::suffix(host.as_bytes()).is_some_and(|suffix| suffix.is_known()) && !FILES.contains(&ending);
    (is_address || could_be).then(|| owned.to_owned())
}

/// Endings of files that are also those of addresses.
const FILES: [&str; 8] = ["md", "zip", "mov", "py", "rs", "sh", "pl", "ps"];

/// Whether nobody can tell from an address where it leads: a number, or a part that is only there to be read.
pub fn hides(address: &str) -> bool {
    let Some(host) = host(address) else { return true };
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let start = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    host.parse::<IpAddr>().is_ok() || start.contains('@') || mixes(&host)
}

/// Whether a name has letters of several alphabets in one word, which only somebody does who wants to look like another.
fn mixes(host: &str) -> bool {
    use unicode_security::MixedScript;
    readable(host).split('.').any(|part| !part.is_single_script())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_belongs_to_somebody() {
        assert_eq!(site("https://news.example.co.uk:8080/today?x=1").unwrap(), "example.co.uk");
        assert_eq!(site("www.Bank.no").unwrap(), "bank.no");
        assert_eq!(site("https://bank.no@evil.com/bank.no").unwrap(), "evil.com");
        assert_eq!(site("http://192.0.2.7/login").unwrap(), "192.0.2.7");
        assert_eq!(site_of_mail("kari@mail.holm.no").unwrap(), "holm.no");
        assert_eq!(site_of_mail("nobody"), None);
    }

    #[test]
    fn what_looks_the_same_is_alike() {
        for (one, other) in [
            ("paypa1.com", "paypal.com"),
            ("rnicrosoft.com", "microsoft.com"),
            ("p0sten.no", "posten.no"),
            ("goog1e.net", "google.com"),
            ("my-bank.no", "mybank.no"),
            // With a small Cyrillic a.
            ("xn--pypal-4ve.com", "paypal.com"),
        ] {
            assert!(are_alike(one, other) && are_alike(other, one), "{one} {other}");
        }
        for (one, other) in [("telia.no", "telia.se"), ("visa.no", "visma.no"), ("dnb.no", "dn.no"), ("a.no", "a.no")] {
            assert!(!are_alike(one, other), "{one} {other}");
        }
    }

    #[test]
    fn words_that_name_a_site() {
        assert_eq!(named("www.bank.no/login").unwrap(), "bank.no");
        assert_eq!(named(" https://login.bank.no. ").unwrap(), "bank.no");
        assert_eq!(named("bank.no").unwrap(), "bank.no");
        for words in ["Pay now", "notes.md", "Node.js", "kari@holm.no", "e.g.", "3.5", "", "…"] {
            assert_eq!(named(words), None, "{words}");
        }
    }

    #[test]
    fn some_addresses_hide_where_they_lead() {
        for address in
            ["http://192.0.2.7/bank", "https://bank.no@evil.com", "https://xn--pypal-4ve.com/", "http://[::1]/"]
        {
            assert!(hides(address), "{address}");
        }
        for address in ["https://bank.no/@kari", "https://blåkors.no", "https://xn--blkors-iua.no"] {
            assert!(!hides(address), "{address}");
        }
    }
}
