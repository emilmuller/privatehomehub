//! What is known about services in advance, so that nobody has to look up addresses.

use hub_protocol::accounts::{Service, Setup, SignIn};

use crate::{
    Part,
    web::{ByHand, Scopes, Web},
};

/// A service the hub has never heard of. The person says where it is, or their email address does.
pub const OTHER: &str = "other";

/// People with a plan there can use its models in other programs, too.
pub const CHATGPT: &str = "chatgpt";

struct Known {
    id: &'static str,
    name: &'static str,
    /// The endings of email addresses there.
    domains: &'static [&'static str],
    /// Where calendars are, for the ones that speak CalDAV and take a password.
    calendars: Option<&'static str>,
    about: &'static str,
    link: &'static str,
    /// Where mail is, for whoever takes it from there and brings it there.
    mail: Option<Mail>,
    /// For the ones that want people to sign in on a page of their own.
    web: Option<Web>,
}

/// How a service lets other programs work with mail.
struct Mail {
    imap: &'static str,
    /// With the port, because some want 465 and others 587.
    smtp: &'static str,
    /// How to get a password that works for this. `None` if none does.
    password: Option<(&'static str, &'static str)>,
}

/// Google, Microsoft and Apple have many people who do not use an address from there. They choose by name.
const KNOWN: &[Known] = &[
    Known {
        id: "icloud",
        name: "iCloud",
        domains: &["icloud.com", "me.com", "mac.com"],
        calendars: Some("https://caldav.icloud.com/"),
        about: "Apple requires an app-specific password. On your Apple Account page, open Sign-In and Security, then \
                App-Specific Passwords, and create one for your hub.",
        link: "https://account.apple.com/",
        mail: Some(Mail {
            imap: "imap.mail.me.com",
            smtp: "smtp.mail.me.com:587",
            password: Some((
                "Apple requires an app-specific password. On your Apple Account page, open Sign-In and Security, then \
                 App-Specific Passwords, and create one for your hub.",
                "https://account.apple.com/",
            )),
        }),
        web: None,
    },
    Known {
        id: "google",
        name: "Google",
        domains: &["gmail.com", "googlemail.com"],
        calendars: None,
        about: "In Google Calendar, open the settings of your calendar and copy the secret address in iCal format. \
                Anyone with this link can read the calendar, so don't share it.",
        link: "https://calendar.google.com/calendar/r/settings",
        mail: Some(Mail {
            imap: "imap.gmail.com",
            smtp: "smtp.gmail.com:465",
            password: Some((
                "Google requires an app password with 16 letters. Create one on the page below. If the page says that \
                 app passwords aren't available, turn on 2-Step Verification first.",
                "https://myaccount.google.com/apppasswords",
            )),
        }),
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
            also: &[("prompt", "select_account")],
            everywhere: &[],
            place: "https://apidata.googleusercontent.com/caldav/v2/{email}/user",
            notice: "Google may warn that this app isn't verified. The app is your own hub, so select Advanced and \
                     continue.",
            registration: Some(ByHand {
                about: "To let people sign in with Google, register your hub with Google once. It's free.",
                steps: &[
                    "Create a project in the Google Cloud console and enable the CalDAV API.",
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
        calendars: None,
        about: "In Outlook, open the calendar settings, then Shared calendars. Publish your calendar and copy the ICS \
                link. Anyone with this link can read the calendar, so don't share it.",
        link: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        mail: Some(Mail { imap: "outlook.office365.com", smtp: "smtp-mail.outlook.com:587", password: None }),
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
            also: &[("prompt", "select_account")],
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
        calendars: Some("https://caldav.fastmail.com/"),
        about: "Fastmail requires an app password. In the Fastmail settings, open Privacy & Security, then App \
                passwords, and create one for your hub.",
        link: "https://app.fastmail.com/settings/security",
        mail: Some(Mail {
            imap: "imap.fastmail.com",
            smtp: "smtp.fastmail.com:465",
            password: Some((
                "Fastmail requires an app password. In the Fastmail settings, open Privacy & Security, then App \
                 passwords, and create one for your hub.",
                "https://app.fastmail.com/settings/security",
            )),
        }),
        web: None,
    },
    Known {
        id: "yahoo",
        name: "Yahoo",
        domains: &["yahoo.com", "ymail.com", "rocketmail.com"],
        calendars: Some("https://caldav.calendar.yahoo.com/"),
        about: "Yahoo requires an app password. On your account page, open Security, then App passwords.",
        link: "https://login.yahoo.com/account/security",
        mail: Some(Mail {
            imap: "imap.mail.yahoo.com",
            smtp: "smtp.mail.yahoo.com:465",
            password: Some((
                "Yahoo requires an app password. On your account page, open Security, then App passwords.",
                "https://login.yahoo.com/account/security",
            )),
        }),
        web: None,
    },
    Known {
        id: "zoho",
        name: "Zoho",
        domains: &["zoho.com", "zohomail.com"],
        calendars: Some("https://calendar.zoho.com/"),
        about: "If you use two-factor authentication with Zoho, create an application-specific password for your hub \
                first.",
        link: "https://accounts.zoho.com/home#security/app_password",
        mail: Some(Mail {
            imap: "imap.zoho.com",
            smtp: "smtp.zoho.com:465",
            password: Some((
                "Turn on IMAP in the Zoho Mail settings. If you use two-factor authentication, also create an \
                 application-specific password for your hub.",
                "https://accounts.zoho.com/home#security/app_password",
            )),
        }),
        web: None,
    },
    Known {
        id: CHATGPT,
        name: "ChatGPT",
        domains: &[],
        calendars: None,
        about: "",
        link: "https://chatgpt.com/settings/usage",
        mail: None,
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

fn service(known: &Known, part: Part, registered: &[String]) -> Service {
    let web = known.web.as_ref().filter(|web| web.scopes(part).is_some());
    let setup = web.and_then(|web| web.registration.as_ref()).map(|by_hand| Setup {
        about: by_hand.about.into(),
        steps: by_hand.steps.iter().map(|step| (*step).into()).collect(),
        link: by_hand.link.into(),
        is_done: registered.iter().any(|id| id == known.id),
    });
    let is_ready = setup.as_ref().is_none_or(|setup| setup.is_done);
    let password = known.mail.as_ref().and_then(|mail| mail.password);
    let sign_in = match (part, web) {
        (_, Some(web)) if is_ready => SignIn::Page { about: Some(web.notice.into()) },
        (Part::Calendars, _) => calendar_sign_in(known),
        (Part::Mail | Part::Models, _) => match password {
            Some((about, link)) => SignIn::Password { about: Some(about.into()), link: Some(link.into()) },
            None => SignIn::Page { about: setup.as_ref().map(|setup| setup.about.clone()) },
        },
    };
    let usage = (part == Part::Models).then(|| known.link.into());
    Service { id: known.id.into(), name: known.name.into(), sign_in, setup, usage }
}

/// Whether the hub can do anything there for this part.
fn is_for(known: &Known, part: Part) -> bool {
    match part {
        Part::Calendars | Part::Mail => known.mail.is_some(),
        Part::Models => known.web.as_ref().is_some_and(|web| web.models.is_some()),
    }
}

fn calendar_sign_in(known: &Known) -> SignIn {
    let (about, link) = (known.about.to_owned(), Some(known.link.to_owned()));
    match known.calendars {
        Some(_) => SignIn::Password { about: Some(about), link },
        None => SignIn::OnlyLink { about, link },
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
        setup: None,
        usage: None,
    }
}

/// All of them, the best known first and whatever else there is last. `registered` are the ones that know this hub.
pub fn all(part: Part, registered: &[String]) -> Vec<Service> {
    let known = KNOWN.iter().filter(|known| is_for(known, part)).map(|known| service(known, part, registered));
    known.chain((part != Part::Models).then(other)).collect()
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
pub fn of(email: &str, part: Part, registered: &[String]) -> Option<Service> {
    let domain = domain(email)?;
    // Some have an address for each country, such as `yahoo.co.uk`.
    let matches = |known: &&Known| {
        known.domains.contains(&domain.as_str())
            || (["yahoo", "hotmail", "live", "outlook"].iter().any(|name| domain.starts_with(&format!("{name}.")))
                && known.domains.iter().any(|one| one.split('.').next() == domain.split('.').next()))
    };
    Some(KNOWN.iter().find(matches).map_or_else(other, |known| service(known, part, registered)))
}

/// The id of the known service that has the mail of an address, going by its ending.
pub fn service_for_mail(email: &str) -> Option<&'static str> {
    let service = of(email, Part::Mail, &[])?.id;
    KNOWN.iter().find(|known| known.id == service).map(|known| known.id)
}

/// The servers for the mail of a known service: the one that has it and the one that sends it.
pub fn servers_for_mail(service: &str) -> Option<(&'static str, &'static str)> {
    let mail = KNOWN.iter().find(|known| known.id == service)?.mail.as_ref()?;
    Some((mail.imap, mail.smtp))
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
    fn mail_and_calendars_have_ways_of_their_own() {
        let way = |part, registered: &[String]| of("me@gmail.com", part, registered).unwrap().sign_in;
        assert!(matches!(way(Part::Calendars, &[]), SignIn::OnlyLink { .. }));
        assert!(matches!(way(Part::Mail, &[]), SignIn::Password { .. }));
        assert!(matches!(way(Part::Mail, &["google".into()]), SignIn::Page { .. }));
        // Microsoft has no calendars that the hub could change.
        let outlook = of("me@outlook.com", Part::Calendars, &["microsoft".into()]).unwrap();
        assert!(matches!(outlook.sign_in, SignIn::OnlyLink { .. }) && outlook.setup.is_none());
    }

    #[test]
    fn an_email_address_says_where_the_calendars_are() {
        let id = |email| of(email, Part::Calendars, &[]).map(|service| service.id);
        assert_eq!(id("mum@icloud.com").as_deref(), Some("icloud"));
        assert_eq!(id("Dad@Yahoo.co.uk").as_deref(), Some("yahoo"));
        assert_eq!(id("me@mailbox.org").as_deref(), Some(OTHER));
        assert_eq!((id("https://a.example/@me"), id("dentist")), (None, None));
        assert!(places_for_calendars(OTHER, None, "me@mailbox.org").contains(&"https://dav.mailbox.org/".into()));
        let typed = places_for_calendars(OTHER, Some("cloud.example/remote.php/dav"), "me");
        assert_eq!(typed, ["https://cloud.example/remote.php/dav", "https://cloud.example/.well-known/caldav"]);
    }
}
