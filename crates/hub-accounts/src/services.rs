//! What is known about services in advance, so that nobody has to look up addresses.

use hub_protocol::accounts::{Service, Setup, SignIn};

use crate::web::Web;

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
    /// For the ones that want people to sign in on a page of their own.
    web: Option<Web>,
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
        web: None,
    },
    Known {
        id: "google",
        name: "Google",
        domains: &["gmail.com", "googlemail.com"],
        calendars: None,
        about: "In Google Calendar, open the settings of your calendar and copy the secret address in iCal format. \
                Whoever has it can read the calendar, so give it to nobody else.",
        link: "https://calendar.google.com/calendar/r/settings",
        web: Some(Web {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            revoke: Some("https://oauth2.googleapis.com/revoke"),
            this_device: "127.0.0.1",
            who: "openid email",
            calendars: "https://www.googleapis.com/auth/calendar",
            place: "https://apidata.googleusercontent.com/caldav/v2/{email}/user",
            notice: "Google may say that it has not checked this app. That is your own hub, so choose Advanced and go on.",
            about: "Google only lets programs in that it knows, so your hub needs a name there. It costs nothing.",
            steps: &[
                "Make a project in the Google Cloud console and turn on the CalDAV API in it.",
                "Under Audience, choose External and publish the app, or everybody has to sign in again every week.",
                "Under Clients, make one of the type Desktop app, and copy its two codes here.",
            ],
            link: "https://console.cloud.google.com/auth/clients",
        }),
    },
    Known {
        id: "microsoft",
        name: "Outlook",
        domains: &["outlook.com", "hotmail.com", "live.com", "msn.com"],
        calendars: None,
        about: "In Outlook, open the calendar settings, then Shared calendars. Publish your calendar and copy the ICS \
                link. Whoever has it can read the calendar, so give it to nobody else.",
        link: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        web: None,
    },
    Known {
        id: "fastmail",
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm"],
        calendars: Some("https://caldav.fastmail.com/"),
        about: "Fastmail wants a password made just for this. In its settings, open Privacy & Security, then App \
                passwords, and make one for your hub.",
        link: "https://app.fastmail.com/settings/security",
        web: None,
    },
    Known {
        id: "yahoo",
        name: "Yahoo",
        domains: &["yahoo.com", "ymail.com", "rocketmail.com"],
        calendars: Some("https://caldav.calendar.yahoo.com/"),
        about: "Yahoo wants a password made just for this. On your account page, open Security, then App passwords.",
        link: "https://login.yahoo.com/account/security",
        web: None,
    },
    Known {
        id: "zoho",
        name: "Zoho",
        domains: &["zoho.com", "zohomail.com"],
        calendars: Some("https://calendar.zoho.com/"),
        about: "If you sign in to Zoho in two steps, make an application-specific password for your hub first.",
        link: "https://accounts.zoho.com/home#security/app_password",
        web: None,
    },
];

fn service(known: &Known, registered: &[String]) -> Service {
    let (about, link) = (known.about.to_owned(), Some(known.link.to_owned()));
    let is_registered = registered.iter().any(|id| id == known.id);
    let sign_in = match (known.calendars, &known.web) {
        (_, Some(web)) if is_registered => SignIn::Page { about: Some(web.notice.into()) },
        (Some(_), _) => SignIn::Password { about: Some(about), link },
        (None, _) => SignIn::OnlyLink { about, link },
    };
    let setup = known.web.as_ref().map(|web| Setup {
        about: web.about.into(),
        steps: web.steps.iter().map(|step| (*step).into()).collect(),
        link: web.link.into(),
        is_done: is_registered,
    });
    Service { id: known.id.into(), name: known.name.into(), sign_in, setup }
}

fn other() -> Service {
    Service {
        id: OTHER.into(),
        name: "Another service".into(),
        sign_in: SignIn::Password {
            about: Some("If you sign in there in two steps, make a password for apps in its settings first.".into()),
            link: None,
        },
        setup: None,
    }
}

/// All of them, the best known first and whatever else there is last. `registered` are the ones that know this hub.
pub fn all(registered: &[String]) -> Vec<Service> {
    KNOWN.iter().map(|known| service(known, registered)).chain([other()]).collect()
}

pub fn web(id: &str) -> Option<&'static Web> {
    KNOWN.iter().find(|known| known.id == id)?.web.as_ref()
}

fn domain(email: &str) -> Option<String> {
    let (name, domain) = email.trim().rsplit_once('@')?;
    let is_one = !name.is_empty() && domain.contains('.') && !domain.contains(['/', ':', ' ']);
    is_one.then(|| domain.to_lowercase())
}

/// Where an email address belongs. `None` if it is not one.
pub fn of(email: &str, registered: &[String]) -> Option<Service> {
    let domain = domain(email)?;
    // Some have an address for each country, such as `yahoo.co.uk`.
    let matches = |known: &&Known| {
        known.domains.contains(&domain.as_str())
            || (["yahoo", "hotmail", "live", "outlook"].iter().any(|name| domain.starts_with(&format!("{name}.")))
                && known.domains.iter().any(|one| one.split('.').next() == domain.split('.').next()))
    };
    Some(KNOWN.iter().find(matches).map_or_else(other, |known| service(known, registered)))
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
        let id = |email| of(email, &[]).map(|service| service.id);
        assert_eq!(id("mum@icloud.com").as_deref(), Some("icloud"));
        assert_eq!(id("Dad@Yahoo.co.uk").as_deref(), Some("yahoo"));
        assert_eq!(id("me@mailbox.org").as_deref(), Some(OTHER));
        assert_eq!((id("https://a.example/@me"), id("dentist")), (None, None));
        assert!(places_for_calendars(OTHER, None, "me@mailbox.org").contains(&"https://dav.mailbox.org/".into()));
        let typed = places_for_calendars(OTHER, Some("cloud.example/remote.php/dav"), "me");
        assert_eq!(typed, ["https://cloud.example/remote.php/dav", "https://cloud.example/.well-known/caldav"]);
    }
}
