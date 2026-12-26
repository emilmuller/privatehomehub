//! What is known about services in advance, so that nobody has to look up addresses.

use hub_protocol::accounts::{GetLink, Part, Service, Setup, SignIn};
use url::form_urlencoded;

use crate::web::{ByHand, Scopes, Web};

/// A service the hub has never heard of. The person says where it is, or their email address does.
pub const OTHER: &str = "other";

/// People with a plan there can use its models in other programs, too.
const CHATGPT: &str = "chatgpt";

/// Many people have more than one account, and the browser would pick for them.
const CHOOSE: &[(&str, &str)] = &[("prompt", "select_account")];

struct Known {
    id: &'static str,
    name: &'static str,
    /// The endings of email addresses there.
    domains: &'static [&'static str],
    /// How to get a password that other programs can use, and where. `None` if none does.
    password: Option<(&'static str, &'static str)>,
    /// Where the calendars of `{email}` are for whoever comes with a password, the most likely place first.
    calendars: &'static [&'static str],
    /// How to get a link that shows a calendar, where the hub does not always get into them.
    calendar_link: Option<(&'static str, &'static str)>,
    /// The server that has the mail, and the one that sends it. With the port, because some want 465 and others 587.
    mail: Option<(&'static str, &'static str)>,
    /// Where people see how much of their plan the hub has used.
    usage: Option<&'static str>,
    /// For the ones that want people to sign in on a page of their own.
    web: Option<Web>,
}

/// Google, Microsoft and Apple have many people who do not use an address from there. They choose by name.
const KNOWN: &[Known] = &[
    Known {
        id: "icloud",
        name: "iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        password: Some((
            "Apple requires an app-specific password. On your Apple Account page, open Sign-In and Security, then \
             App-Specific Passwords, and create one for your hub.",
            "https://account.apple.com/",
        )),
        calendars: &["https://caldav.icloud.com/"],
        calendar_link: None,
        mail: Some(("imap.mail.me.com", "smtp.mail.me.com:587")),
        usage: None,
        web: None,
    },
    Known {
        id: "google",
        name: "Google",
        domains: &["gmail.com", "googlemail.com"],
        password: Some((
            "Google requires an app password with 16 letters. Create one on the page below. If the page says that app \
             passwords aren't available, turn on 2-Step Verification first.",
            "https://myaccount.google.com/apppasswords",
        )),
        // The new address only takes keys from Google's own page. This is the one from before, which takes app
        // passwords. Google may turn it off one day, and then there is still the link.
        calendars: &[
            "https://www.google.com/calendar/dav/{email}/user",
            "https://www.google.com/calendar/dav/{email}/events/",
        ],
        calendar_link: Some((
            "In Google Calendar, open the settings of your calendar and copy the secret address in iCal format. Anyone \
             with this link can read the calendar, so don't share it.",
            "https://calendar.google.com/calendar/r/settings",
        )),
        mail: Some(("imap.gmail.com", "smtp.gmail.com:465")),
        usage: None,
        web: Some(Web {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            revoke: Some("https://oauth2.googleapis.com/revoke"),
            this_device: "http://127.0.0.1:{port}",
            who: "openid email",
            calendars: Some(Scopes {
                wanted: "https://www.googleapis.com/auth/calendar",
                needed: "https://www.googleapis.com/auth/calendar",
            }),
            mail: Some(Scopes { wanted: "https://mail.google.com/", needed: "https://mail.google.com/" }),
            models: None,
            also: CHOOSE,
            everywhere: &[],
            place: "https://apidata.googleusercontent.com/caldav/v2/{email}/user",
            notice: "Google may warn that this app isn't verified. The app is your own hub, so select Advanced and \
                     continue.",
            registration: Some(ByHand {
                about: "To let people sign in with Google, register your hub with Google once. It's free.",
                steps: &[
                    "Create a project in the Google Cloud console and enable the Gmail API and the CalDAV API.",
                    "Under Audience, select External and publish the app. Otherwise everyone has to sign in again every \
                     week.",
                    "Under Clients, create a client of the type Desktop app, and copy its ID and secret here.",
                ],
                link: "https://console.cloud.google.com/auth/clients",
            }),
        }),
    },
    Known {
        id: "microsoft",
        name: "Outlook",
        domains: &["outlook.com", "hotmail.com", "live.com", "msn.com"],
        password: None,
        calendars: &[],
        calendar_link: Some((
            "In Outlook, open the calendar settings, then Shared calendars. Publish your calendar and copy the ICS link. \
             Anyone with this link can read the calendar, so don't share it.",
            "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        )),
        mail: Some(("outlook.office365.com", "smtp-mail.outlook.com:587")),
        usage: None,
        web: Some(Web {
            authorize: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            revoke: None,
            this_device: "http://localhost:{port}",
            who: "openid email profile offline_access",
            calendars: None,
            mail: Some(Scopes {
                wanted: "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send",
                needed: "https://outlook.office.com/IMAP.AccessAsUser.All",
            }),
            models: None,
            also: CHOOSE,
            everywhere: &[],
            place: "",
            notice: "Microsoft asks if this app can read and send your mail. The app is your own hub.",
            registration: Some(ByHand {
                about: "To let people sign in with Microsoft, register your hub with Microsoft once. It's free.",
                steps: &[
                    "Open App registrations in Microsoft Entra and create a registration that also allows personal \
                     accounts.",
                    "Under Authentication, add the platform Mobile and desktop applications with the address \
                     http://localhost, and allow public client flows.",
                    "Copy the Application (client) ID here. You don't need a secret.",
                ],
                link: "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
            }),
        }),
    },
    Known {
        id: "fastmail",
        name: "Fastmail",
        domains: &["fastmail.com", "fastmail.fm"],
        password: Some((
            "Fastmail requires an app password. In the Fastmail settings, open Privacy & Security, then App passwords, \
             and create one for your hub that has access to everything you turn on here.",
            "https://app.fastmail.com/settings/security",
        )),
        calendars: &["https://caldav.fastmail.com/"],
        calendar_link: None,
        mail: Some(("imap.fastmail.com", "smtp.fastmail.com:465")),
        usage: None,
        web: None,
    },
    Known {
        id: "yahoo",
        name: "Yahoo",
        domains: &["yahoo.com", "ymail.com", "rocketmail.com"],
        password: Some((
            "Yahoo requires an app password. On your account page, open Security, then App passwords.",
            "https://login.yahoo.com/account/security",
        )),
        calendars: &["https://caldav.calendar.yahoo.com/"],
        calendar_link: None,
        mail: Some(("imap.mail.yahoo.com", "smtp.mail.yahoo.com:465")),
        usage: None,
        web: None,
    },
    Known {
        id: "zoho",
        name: "Zoho",
        domains: &["zoho.com", "zohomail.com"],
        password: Some((
            "If you use two-factor authentication with Zoho, create an application-specific password for your hub \
             first. For email, also turn on IMAP in the Zoho Mail settings.",
            "https://accounts.zoho.com/home#security/app_password",
        )),
        calendars: &["https://calendar.zoho.com/"],
        calendar_link: None,
        mail: Some(("imap.zoho.com", "smtp.zoho.com:465")),
        usage: None,
        web: None,
    },
    Known {
        id: CHATGPT,
        name: "ChatGPT",
        domains: &[],
        password: None,
        calendars: &[],
        calendar_link: None,
        mail: None,
        usage: Some("https://chatgpt.com/settings/usage"),
        // https://developers.openai.com/siwc/token-sharing-open-source
        web: Some(Web {
            authorize: "https://auth.openai.com/api/accounts/authorize",
            token: "https://auth.openai.com/api/accounts/oauth/token",
            revoke: Some("https://auth.openai.com/api/accounts/oauth/revoke"),
            this_device: "http://127.0.0.1:{port}/auth/callback",
            who: "openid profile email offline_access",
            calendars: None,
            mail: None,
            models: Some(Scopes {
                wanted: "resource.invoke chatgpt.tokens.use.direct",
                needed: "chatgpt.tokens.use.direct",
            }),
            also: &[],
            everywhere: &[("resource", "https://api.openai.com/v1")],
            place: "https://api.openai.com/v1",
            notice: "Your requests to the assistant then count toward the usage limits of your ChatGPT plan.",
            registration: None,
        }),
    },
];

fn known(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|known| known.id == id)
}

pub fn name(id: &str) -> &'static str {
    known(id).map_or("The service", |known| known.name)
}

fn service(known: &Known, registered: &[String]) -> Service {
    let setup = known.web.as_ref().and_then(|web| web.registration.as_ref()).map(|by_hand| Setup {
        about: by_hand.about.into(),
        steps: by_hand.steps.iter().map(|step| (*step).into()).collect(),
        link: by_hand.link.into(),
        is_done: registered.iter().any(|id| id == known.id),
    });
    let is_ready = setup.as_ref().is_none_or(|setup| setup.is_done);
    let has_calendars = |on_page: bool| match &known.web {
        Some(web) if on_page => web.calendars.is_some(),
        _ => !known.calendars.is_empty(),
    };
    let (sign_in, has_calendars) = match (&known.web, known.password) {
        (Some(web), _) if is_ready => (SignIn::Page { about: Some(web.notice.into()) }, has_calendars(true)),
        (_, Some((about, link))) => {
            (SignIn::Password { about: Some(about.into()), link: Some(link.into()) }, has_calendars(false))
        }
        (_, None) => (SignIn::Page { about: setup.as_ref().map(|setup| setup.about.clone()) }, has_calendars(true)),
    };
    let has_models = known.web.as_ref().is_some_and(|web| web.models.is_some());
    let parts =
        [(Part::Mail, known.mail.is_some()), (Part::Calendars, has_calendars), (Part::Models, has_models)].into_iter();
    Service {
        id: known.id.into(),
        name: known.name.into(),
        sign_in,
        parts: parts.filter_map(|(part, is_there)| is_there.then_some(part)).collect(),
        calendar_link: known.calendar_link.map(|(about, link)| GetLink { about: about.into(), link: link.into() }),
        setup,
        usage: known.usage.map(Into::into),
    }
}

fn other() -> Service {
    Service {
        id: OTHER.into(),
        name: "Other provider".into(),
        sign_in: SignIn::Password {
            about: Some(
                "If you use two-factor authentication there, create an app password in its settings first.".into(),
            ),
            link: None,
        },
        parts: vec![Part::Mail, Part::Calendars],
        calendar_link: None,
        setup: None,
        usage: None,
    }
}

/// All of them, the best known first and whatever else there is last. `registered` are the ones that know this hub.
pub fn all(registered: &[String]) -> Vec<Service> {
    KNOWN.iter().map(|known| service(known, registered)).chain([other()]).collect()
}

pub fn web(id: &str) -> Option<&'static Web> {
    known(id)?.web.as_ref()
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

/// The id of the known service that has the mail of an address, going by its ending.
pub fn service_for_mail(email: &str) -> Option<&'static str> {
    known(&of(email, &[])?.id).map(|known| known.id)
}

/// The servers for the mail of a known service: the one that has it and the one that sends it.
pub fn servers_for_mail(service: &str) -> Option<(&'static str, &'static str)> {
    known(service)?.mail
}

/// Where to look for the calendars of somebody who came with a password, the most likely place first. `typed` is what
/// they said themselves.
pub fn places_for_calendars(service: &str, typed: Option<&str>, username: &str) -> Vec<String> {
    if let Some(address) = typed.map(str::trim).filter(|address| !address.is_empty()) {
        let address = if address.contains("://") { address.to_owned() } else { format!("https://{address}") };
        let known = address.split_once("://").and_then(|(scheme, rest)| {
            Some(format!("{scheme}://{}/.well-known/caldav", rest.split(['/', '?']).next()?))
        });
        return [address].into_iter().chain(known).collect();
    }
    if let Some(known) = known(service) {
        return known.calendars.iter().map(|place| with_email(place, username)).collect();
    }
    let Some(domain) = domain(username) else { return vec![] };
    vec![
        format!("https://{domain}/.well-known/caldav"),
        format!("https://caldav.{domain}/"),
        format!("https://dav.{domain}/"),
    ]
}

/// The same address with `{email}` filled in.
pub fn with_email(place: &str, email: &str) -> String {
    let email: String = form_urlencoded::byte_serialize(email.as_bytes()).collect();
    place.replace("{email}", &email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sign_in_is_for_everything_a_service_has() {
        const BOTH: &[Part] = &[Part::Mail, Part::Calendars];
        let google = |registered: &[String]| of("me@gmail.com", registered).unwrap();
        assert!(matches!(google(&[]).sign_in, SignIn::Password { .. }));
        assert!(matches!(google(&["google".into()]).sign_in, SignIn::Page { .. }));
        assert_eq!((google(&[]).parts, google(&["google".into()]).parts), (BOTH.into(), BOTH.into()));
        assert_eq!(of("me@icloud.com", &[]).unwrap().parts, BOTH);
        // Microsoft has no calendars that the hub could change.
        let outlook = of("me@outlook.com", &["microsoft".into()]).unwrap();
        assert_eq!(outlook.parts, [Part::Mail]);
        assert!(outlook.calendar_link.is_some());
        // And ChatGPT introduces hubs by itself, so nobody has to do that first.
        let chatgpt = service(known(CHATGPT).unwrap(), &[]);
        assert!(matches!(chatgpt.sign_in, SignIn::Page { .. }) && chatgpt.setup.is_none());
        assert_eq!(chatgpt.parts, [Part::Models]);
    }

    #[test]
    fn an_email_address_says_where_the_calendars_are() {
        let id = |email| of(email, &[]).map(|service| service.id);
        assert_eq!(id("mum@icloud.com").as_deref(), Some("icloud"));
        assert_eq!(id("Dad@Yahoo.co.uk").as_deref(), Some("yahoo"));
        assert_eq!(id("me@mailbox.org").as_deref(), Some(OTHER));
        assert_eq!((id("https://a.example/@me"), id("dentist")), (None, None));
        assert!(places_for_calendars(OTHER, None, "me@mailbox.org").contains(&"https://dav.mailbox.org/".into()));
        let google = places_for_calendars("google", None, "me@gmail.com");
        assert_eq!(google[0], "https://www.google.com/calendar/dav/me%40gmail.com/user");
        let typed = places_for_calendars(OTHER, Some("cloud.example/remote.php/dav"), "me");
        assert_eq!(typed, ["https://cloud.example/remote.php/dav", "https://cloud.example/.well-known/caldav"]);
    }
}
