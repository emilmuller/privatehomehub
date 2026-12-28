//! What to ask for each storage service. Their settings are all a little different, and most of it nobody needs to know.

use hub_protocol::{PlaceConfig, S3, Secret, WebDav};

/// One thing to fill in.
pub struct Question {
    pub label: &'static str,
    pub example: &'static str,
    pub secret: bool,
    /// What was entered for a place that is there already.
    answer: fn(&PlaceConfig) -> Option<String>,
}

pub struct Service {
    /// Goes with [`Offer::id`](hub_protocol::Offer).
    pub id: &'static str,
    /// The same as in the offer, for where there are no prices.
    pub name: &'static str,
    /// What is good and bad about it.
    pub about: &'static str,
    /// What to do over there first.
    pub steps: &'static str,
    /// Where to do it.
    pub site: &'static str,
    pub questions: &'static [Question],
    place: fn(&[String]) -> Result<PlaceConfig, &'static str>,
}

type Answer = fn(&PlaceConfig) -> Option<String>;

const fn ask(label: &'static str, example: &'static str, answer: Answer) -> Question {
    Question { label, example, secret: false, answer }
}

const fn secret(label: &'static str, answer: Answer) -> Question {
    Question { label, example: "", secret: true, answer }
}

const fn bucket_name() -> Question {
    ask("Bucket name", "our-home-backup", |place| of_s3(place, |s3| Some(s3.bucket.clone())))
}

const KEY_ID: Answer = |place| of_s3(place, |s3| Some(s3.access_key_id.clone()));
const KEY: Answer = |place| of_s3(place, |s3| Some(s3.secret_access_key.expose().into()));
const HOST: Answer = |place| of_s3(place, |s3| s3.endpoint.as_deref().map(|address| host(address).into()));

fn of_s3(place: &PlaceConfig, answer: fn(&S3) -> Option<String>) -> Option<String> {
    if let PlaceConfig::S3(s3) = place { answer(s3) } else { None }
}

fn of_web_dav(place: &PlaceConfig, answer: fn(&WebDav) -> &str) -> Option<String> {
    if let PlaceConfig::WebDav(dav) = place { Some(answer(dav).into()) } else { None }
}

const AMAZON: &[Question] = &[bucket_name(), ask("Access key ID", "AKIA…", KEY_ID), secret("Secret access key", KEY)];
const ARCHIVE: &str = "Cheapest. Best as a last resort, because restoring takes up to two days.";
const AMAZON_STEPS: &str =
    "Create a bucket in this region, and a user with an access key that only has access to this bucket.";
const AMAZON_SITE: &str = "https://console.aws.amazon.com/s3/home";

pub const SERVICES: &[Service] = &[
    Service {
        id: "aws-deep-archive-stockholm",
        name: "Amazon Deep Archive, Stockholm",
        about: ARCHIVE,
        steps: AMAZON_STEPS,
        site: AMAZON_SITE,
        questions: AMAZON,
        place: |answers| Ok(amazon("eu-north-1", Some("DEEP_ARCHIVE"), answers)),
    },
    Service {
        id: "aws-deep-archive-frankfurt",
        name: "Amazon Deep Archive, Frankfurt",
        about: ARCHIVE,
        steps: AMAZON_STEPS,
        site: AMAZON_SITE,
        questions: AMAZON,
        place: |answers| Ok(amazon("eu-central-1", Some("DEEP_ARCHIVE"), answers)),
    },
    Service {
        id: "aws-standard-stockholm",
        name: "Amazon S3, Stockholm",
        about: "Fast, but more expensive than the others.",
        steps: AMAZON_STEPS,
        site: AMAZON_SITE,
        questions: AMAZON,
        place: |answers| Ok(amazon("eu-north-1", None, answers)),
    },
    Service {
        id: "backblaze-b2",
        name: "Backblaze B2",
        about: "Fast. The first 10 GB are free.",
        steps: "Create a private bucket, then an application key that only has access to this bucket.",
        site: "https://secure.backblaze.com/b2_buckets.htm",
        questions: &[
            bucket_name(),
            ask("Bucket endpoint", "s3.eu-central-003.backblazeb2.com", HOST),
            ask("Key ID", "", KEY_ID),
            secret("Application key", KEY),
        ],
        place: |answers| {
            let host = host(&answers[1]);
            let region = host.strip_prefix("s3.").and_then(|host| host.strip_suffix(".backblazeb2.com"));
            let region = region.ok_or("The endpoint looks like s3.eu-central-003.backblazeb2.com")?;
            Ok(s3(Some(format!("https://{host}")), region, None, &answers[0], &answers[2], &answers[3]))
        },
    },
    Service {
        id: "hetzner-storage-box",
        name: "Hetzner Storage Box",
        about: "Fixed monthly price. Stored in Germany or Finland.",
        steps: "Order a Storage Box, then enable WebDAV and external access in its settings.",
        site: "https://console.hetzner.com",
        questions: &[
            ask("Username", "u123456", |place| of_web_dav(place, |dav| &dav.username)),
            secret("Password", |place| of_web_dav(place, |dav| dav.password.expose())),
        ],
        place: |answers| {
            let username = answers[0].clone();
            if !username.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || username.is_empty() {
                return Err("The username looks like u123456");
            }
            // Sub-accounts live at the address of the box, too.
            Ok(PlaceConfig::WebDav(WebDav {
                url: format!("https://{username}.your-storagebox.de"),
                username,
                password: Secret::new(answers[1].clone()),
                prefix: FOLDER.into(),
            }))
        },
    },
    Service {
        id: "cloudflare-r2",
        name: "Cloudflare R2",
        about: "Fast. The first 10 GB are free.",
        steps: "Create a bucket, then an API token with read and write access to only this bucket.",
        site: "https://dash.cloudflare.com/?to=/:account/r2",
        questions: &[
            bucket_name(),
            ask("Account ID", "", |place| HOST(place)?.split('.').next().map(Into::into)),
            ask("Access key ID", "", KEY_ID),
            secret("Secret access key", KEY),
        ],
        place: |answers| {
            let account = host(&answers[1]);
            let account = account.split('.').next().unwrap_or_default();
            if account.is_empty() || !account.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err("The account ID only has letters and numbers");
            }
            let endpoint = format!("https://{account}.r2.cloudflarestorage.com");
            Ok(s3(Some(endpoint), "auto", None, &answers[0], &answers[2], &answers[3]))
        },
    },
    Service {
        id: "wasabi",
        name: "Wasabi",
        about: "Fast. You always pay for at least 1 TB.",
        steps: "Create a bucket in Frankfurt (eu-central-2), and a user with an access key for only this bucket.",
        site: "https://console.wasabisys.com",
        questions: AMAZON,
        place: |answers| {
            let endpoint = "https://s3.eu-central-2.wasabisys.com".to_owned();
            Ok(s3(Some(endpoint), "eu-central-2", None, &answers[0], &answers[1], &answers[2]))
        },
    },
];

const FOLDER: &str = "private-home-hub";

impl Service {
    /// `answers` are in the order of the questions.
    pub fn place(&self, answers: &[String]) -> Result<PlaceConfig, &'static str> {
        let answers: Vec<String> = answers.iter().map(|answer| answer.trim().to_owned()).collect();
        if answers.len() != self.questions.len() || answers.iter().any(String::is_empty) {
            return Err("Fill in all fields");
        }
        (self.place)(&answers)
    }

    /// The answers that lead to this very place. `None` if it is with another service.
    fn answers(&self, place: &PlaceConfig) -> Option<Vec<String>> {
        let answers: Vec<String> =
            self.questions.iter().map(|question| (question.answer)(place)).collect::<Option<_>>()?;
        let same = |found: PlaceConfig| serde_json::to_value(found).ok() == serde_json::to_value(place).ok();
        self.place(&answers).is_ok_and(same).then_some(answers)
    }
}

/// What to enter to get to a place again, with the name of the service. Nothing for a disk, which only has to be connected.
pub fn sign_in(place: &PlaceConfig) -> Option<(String, Vec<(&'static str, String)>)> {
    let answers = |service: &'static Service| Some((service, service.answers(place)?));
    if let Some((service, answers)) = SERVICES.iter().find_map(answers) {
        let labels = service.questions.iter().map(|question| question.label);
        return Some((service.name.into(), labels.zip(answers).collect()));
    }
    // Whoever wrote this into the settings by hand knows what it means.
    match place {
        PlaceConfig::Folder(_) => None,
        PlaceConfig::S3(s3) => {
            let mut rows = vec![
                ("Bucket name", s3.bucket.clone()),
                ("Region", s3.region.clone()),
                ("Folder", s3.prefix.clone()),
                ("Access key ID", s3.access_key_id.clone()),
                ("Secret access key", s3.secret_access_key.expose().into()),
            ];
            rows.extend(s3.storage_class.clone().map(|class| ("Storage class", class)));
            Some((s3.endpoint.as_deref().map_or("Amazon S3", host).into(), rows))
        }
        PlaceConfig::WebDav(dav) => {
            let rows = vec![
                ("Address", dav.url.clone()),
                ("Folder", dav.prefix.clone()),
                ("Username", dav.username.clone()),
                ("Password", dav.password.expose().into()),
            ];
            Some(("WebDAV".into(), rows))
        }
    }
}

fn amazon(region: &str, class: Option<&str>, answers: &[String]) -> PlaceConfig {
    s3(None, region, class, &answers[0], &answers[1], &answers[2])
}

fn s3(
    endpoint: Option<String>,
    region: &str,
    class: Option<&str>,
    bucket: &str,
    key_id: &str,
    key: &str,
) -> PlaceConfig {
    PlaceConfig::S3(S3 {
        endpoint,
        region: region.into(),
        bucket: bucket.into(),
        prefix: FOLDER.into(),
        access_key_id: key_id.into(),
        secret_access_key: Secret::new(key),
        storage_class: class.map(Into::into),
    })
}

/// People paste addresses with and without `https://`.
fn host(address: &str) -> &str {
    address.trim_start_matches("https://").trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: &str, answers: &[&str]) -> Result<PlaceConfig, &'static str> {
        let service = SERVICES.iter().find(|service| service.id == id).unwrap();
        service.place(&answers.iter().map(|answer| (*answer).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn answers_become_places() {
        let endpoint = "https://s3.eu-central-003.backblazeb2.com/";
        let PlaceConfig::S3(b2) = place("backblaze-b2", &[" photos ", endpoint, "id", "key"]).unwrap() else {
            panic!()
        };
        assert_eq!((b2.bucket.as_str(), b2.region.as_str()), ("photos", "eu-central-003"));
        assert_eq!(b2.endpoint.as_deref(), Some("https://s3.eu-central-003.backblazeb2.com"));
        assert!(place("backblaze-b2", &["photos", "evil.example.com", "id", "key"]).is_err());

        assert!(place("aws-deep-archive-stockholm", &["photos", "id", "key"]).unwrap().is_frozen());
        assert!(place("aws-deep-archive-stockholm", &["photos", "id", ""]).is_err());
        assert!(place("hetzner-storage-box", &["evil.example.com/", "secret"]).is_err());
    }

    #[test]
    fn places_become_answers_again() {
        let given: &[(&str, &[&str])] = &[
            ("aws-deep-archive-frankfurt", &["photos", "AKIA1", "key"]),
            ("aws-standard-stockholm", &["photos", "AKIA1", "key"]),
            ("backblaze-b2", &["photos", "s3.eu-central-003.backblazeb2.com", "id", "key"]),
            ("hetzner-storage-box", &["u123456-sub1", "secret"]),
            ("cloudflare-r2", &["photos", "abc123", "id", "key"]),
            ("wasabi", &["photos", "id", "key"]),
        ];
        for (id, answers) in given {
            let name = SERVICES.iter().find(|service| service.id == *id).unwrap().name;
            let (found, rows) = sign_in(&place(id, answers).unwrap()).unwrap();
            assert_eq!(found, name);
            assert_eq!(rows.iter().map(|(_, answer)| answer.as_str()).collect::<Vec<_>>(), *answers, "{id}");
        }
        // Not one of ours, so everything about it is there.
        let PlaceConfig::S3(own) = place("wasabi", &["photos", "id", "key"]).unwrap() else { panic!() };
        let own = S3 { endpoint: Some("https://nas.example:9000".into()), ..own };
        let (name, rows) = sign_in(&PlaceConfig::S3(own)).unwrap();
        assert_eq!((name.as_str(), rows.len()), ("nas.example:9000", 5));
        assert!(sign_in(&PlaceConfig::Folder(hub_protocol::Folder { path: "/media/blue".into() })).is_none());
    }
}
