//! What is known about services in advance, so that nobody has to look up addresses.

use hub_protocol::accounts::{Service, SignIn};

/// A service the hub has never heard of. The person says where it is, or their email address does.
pub const OTHER: &str = "other";

struct Known {
    id: &'static str,
    name: &'static str,
    /// The endings of email addresses there.
    domains: &'static [&'static str],
    /// Where calendars are, for the ones that speak CalDAV and take a password.
    calendars: Option<&'static str>,
    about: &'static str,
    link: &'static str,
}

/// Google, Microsoft and Apple have many people who do not use an address from there. They choose by name.
const KNOWN: &[Known] = &[
    Known {
        id: "icloud",
        name: "iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        calendars: Some("https://caldav.icloud.com/"),
        about: "Apple wants a password made just for this. On your Apple Account page, open Sign-In and Security, then \
                App-Specific Passwords, and make one for your hub.",
        link: "https://account.apple.com/",
    },
    Known {
        id: "google",
        name: "Google",
        domains: &["gmail.com", "googlemail.com"],
        calendars: None,
        about: "In Google Calendar, open the settings of your calendar and copy the secret address in iCal format. \
                Whoever has it can read the calendar, so give it to nobody else.",
        link: "https://calendar.google.com/calendar/r/settings",
    },
    Known {
        id: "microsoft",
        name: "Outlook",
        domains: &["outlook.com", "hotmail.com", "live.com", "msn.com"],
        calendars: None,
        about: "In Outlook, open the calendar settings, then Shared calendars. Publish your calendar and copy the ICS \
                link. Whoever has it can read the calendar, so give it to nobody else.",
        link: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
    },
    Known {
        id: "fastmail",
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm"],
        calendars: Some("https://caldav.fastmail.com/"),
        about: "Fastmail wants a password made just for this. In its settings, open Privacy & Security, then App \
                passwords, and make one for your hub.",
        link: "https://app.fastmail.com/settings/security",
    },
    Known {
        id: "yahoo",
        name: "Yahoo",
        domains: &["yahoo.com", "ymail.com", "rocketmail.com"],
        calendars: Some("https://caldav.calendar.yahoo.com/"),
        about: "Yahoo wants a password made just for this. On your account page, open Security, then App passwords.",
        link: "https://login.yahoo.com/account/security",
    },
    Known {
        id: "zoho",
        name: "Zoho",
        domains: &["zoho.com", "zohomail.com"],
        calendars: Some("https://calendar.zoho.com/"),
        about: "If you sign in to Zoho in two steps, make an application-specific password for your hub first.",
        link: "https://accounts.zoho.com/home#security/app_password",
    },
];

fn service(known: &Known) -> Service {
    let (about, link) = (known.about.to_owned(), Some(known.link.to_owned()));
    let sign_in = match known.calendars {
        Some(_) => SignIn::Password { about: Some(about), link },
        None => SignIn::OnlyLink { about, link },
    };
    Service { id: known.id.into(), name: known.name.into(), sign_in }
}

fn other() -> Service {
    Service {
        id: OTHER.into(),
        name: "Another service".into(),
        sign_in: SignIn::Password {
            about: Some("If you sign in there in two steps, make a password for apps in its settings first.".into()),
            link: None,
        },
    }
}

/// All of them, the best known first and whatever else there is last.
pub fn all() -> Vec<Service> {
    KNOWN.iter().map(service).chain([other()]).collect()
}

pub fn get(id: &str) -> Option<Service> {
    all().into_iter().find(|service| service.id == id)
}

fn domain(email: &str) -> Option<String> {
    let (name, domain) = email.trim().rsplit_once('@')?;
    let is_one = !name.is_empty() && domain.contains('.') && !domain.contains(['/', ':', ' ']);
    is_one.then(|| domain.to_lowercase())
}

/// Where an email address belongs. `None` if it is not one.
pub fn of(email: &str) -> Option<Service> {
    let domain = domain(email)?;
    // Some have an address for each country, such as `yahoo.co.uk`.
    let matches = |known: &&Known| {
        known.domains.contains(&domain.as_str())
            || (["yahoo", "hotmail", "live", "outlook"].iter().any(|name| domain.starts_with(&format!("{name}.")))
                && known.domains.iter().any(|one| one.split('.').next() == domain.split('.').next()))
    };
    Some(KNOWN.iter().find(matches).map_or_else(other, service))
}

/// Where to look for the calendars of an account, the most likely place first.
pub fn places_for_calendars(service: &str, address: Option<&str>, username: &str) -> Vec<String> {
    if let Some(address) = address.map(str::trim).filter(|address| !address.is_empty()) {
        let address = if address.contains("://") { address.to_owned() } else { format!("https://{address}") };
        let known = address.split_once("://").and_then(|(scheme, rest)| {
            Some(format!("{scheme}://{}/.well-known/caldav", rest.split(['/', '?']).next()?))
        });
        return [address].into_iter().chain(known).collect();
    }
    if let Some(place) = KNOWN.iter().find(|known| known.id == service).and_then(|known| known.calendars) {
        return vec![place.into()];
    }
    let Some(domain) = domain(username) else { return vec![] };
    vec![
        format!("https://{domain}/.well-known/caldav"),
        format!("https://caldav.{domain}/"),
        format!("https://dav.{domain}/"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_email_address_says_where_the_calendars_are() {
        let id = |email| of(email).map(|service| service.id);
        assert_eq!(id("mum@icloud.com").as_deref(), Some("icloud"));
        assert_eq!(id("Dad@Yahoo.co.uk").as_deref(), Some("yahoo"));
        assert_eq!(id("me@mailbox.org").as_deref(), Some(OTHER));
        assert_eq!((id("https://a.example/@me"), id("dentist")), (None, None));
        assert!(places_for_calendars(OTHER, None, "me@mailbox.org").contains(&"https://dav.mailbox.org/".into()));
        let typed = places_for_calendars(OTHER, Some("cloud.example/remote.php/dav"), "me");
        assert_eq!(typed, ["https://cloud.example/remote.php/dav", "https://cloud.example/.well-known/caldav"]);
    }
}
