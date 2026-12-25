//! The models that people bring for themselves: an account with a provider that they pay for, or a computer of their own.
//!
//! They are only ever used for the work of the person who brought them, and nobody else hears of them. What is done for
//! several people, such as answers in a chat, is always up to the home.

use std::{
    collections::HashSet,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

use hub_protocol::ai::{AiProvider, AiSettings};
use hub_safe::Safe;
use reqwest::Url;
use uuid::Uuid;

use crate::{
    settings::{Limits, Settings},
    spending::Spending,
    standins::{Candidate, Payer},
};

/// Where all of them are.
pub struct Shelf {
    folder: PathBuf,
    safe: Safe,
    /// Lets people bring what runs on the hub's own computer. Only for tests.
    this_computer: bool,
}

impl Shelf {
    /// `folder` is where the settings of the home are, too.
    pub fn new(folder: &Path, safe: Safe, this_computer: bool) -> anyhow::Result<Self> {
        let folder = folder.join("ai-own");
        std::fs::create_dir_all(&folder)?;
        Ok(Self { folder, safe, this_computer })
    }

    pub fn open(&self, account: Uuid, person: Uuid) -> anyhow::Result<Arc<Own>> {
        let settings = Settings::open(self.file(account, ""), self.safe.clone(), in_safe(account))?;
        let spending = Spending::open(self.file(account, "-spending"));
        Ok(Arc::new(Own { person, settings, spending, this_computer: self.this_computer }))
    }

    /// Forgets what this account brought, with the keys.
    pub fn forget(&self, account: Uuid) -> anyhow::Result<()> {
        for name in self.safe.names(&in_safe(account)) {
            self.safe.remove(&name)?;
        }
        for of in ["", "-spending"] {
            match std::fs::remove_file(self.file(account, of)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn file(&self, account: Uuid, of: &str) -> PathBuf {
        self.folder.join(format!("{account}{of}.json"))
    }
}

fn in_safe(account: Uuid) -> String {
    format!("ai-own/{account}/")
}

pub struct Own {
    person: Uuid,
    pub settings: Settings,
    pub spending: Spending,
    this_computer: bool,
}

impl Own {
    pub fn person(&self) -> Uuid {
        self.person
    }

    pub fn models(self: &Arc<Self>) -> Vec<Candidate> {
        self.settings.models(&Payer::Person(self.clone()))
    }

    pub fn limits(&self) -> Limits {
        Limits { all: self.settings.get().monthly_dollars, person: None }
    }

    /// Whether somebody may use this. What runs on the hub's computer itself is only for whoever looks after it.
    pub fn check(&self, provider: &AiProvider) -> Result<(), String> {
        match self.this_computer || is_elsewhere(provider) {
            true => Ok(()),
            false => Err(format!("{} can't be on the hub's own computer", provider.name)),
        }
    }

    /// Takes over what somebody has changed. `taken` are the names of the home's models. The error says what a person has
    /// to correct.
    pub fn change(&self, new: AiSettings, taken: &HashSet<String>) -> Result<(), String> {
        new.providers.iter().try_for_each(|provider| self.check(provider))?;
        let mut names: HashSet<String> = new.models.iter().map(|model| model.name.clone()).collect();
        let mut models = new.models;
        for model in &mut models {
            // Whoever chooses a model has to be able to tell who pays for it.
            if taken.contains(&model.name) {
                let name = own_name(&model.name, &names);
                names.insert(name.clone());
                model.name = name;
            }
        }
        // Everything else is up to the home.
        let AiSettings { providers, monthly_dollars, .. } = new;
        self.settings.change(AiSettings { providers, models, monthly_dollars, ..AiSettings::default() })
    }
}

fn own_name(name: &str, taken: &HashSet<String>) -> String {
    let mut own = format!("{name} (yours)");
    let mut number = 2;
    while taken.contains(&own) {
        own = format!("{name} (yours {number})");
        number += 1;
    }
    own
}

fn is_elsewhere(provider: &AiProvider) -> bool {
    let Some(address) = &provider.address else { return true };
    let Some(host) = Url::parse(address).ok().and_then(|url| url.host_str().map(str::to_owned)) else { return true };
    match host.trim_matches(['[', ']']).parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => !(ip.is_loopback() || ip.is_unspecified() || ip.is_link_local()),
        Ok(IpAddr::V6(ip)) => !(ip.is_loopback() || ip.is_unspecified()),
        Err(_) => {
            let name = host.trim_end_matches('.');
            name != "localhost" && !name.ends_with(".localhost")
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::{AiEffort, AiModel, AiProtocol, AiUse, ChosenBy};

    use super::*;
    use crate::settings::{OF_THE_HOME, Wishes};

    fn settings(names: &[&str], address: Option<&str>) -> AiSettings {
        let provider = AiProvider {
            name: "Claude".into(),
            protocol: AiProtocol::Claude,
            address: address.map(Into::into),
            key: Some("sk-secret".into()),
            has_key: true,
        };
        let model = |name: &&str| AiModel {
            name: name.to_string(),
            provider: "Claude".into(),
            model: "claude-opus-5-6".into(),
            context_window: 200_000,
            max_output: 8000,
            effort: AiEffort::Medium,
            web_search: true,
            price: None,
        };
        AiSettings { providers: vec![provider], models: names.iter().map(model).collect(), ..AiSettings::default() }
    }

    #[test]
    fn what_somebody_brings_is_only_for_them_and_paid_by_them() {
        let place = tempfile::tempdir().unwrap();
        let safe = Safe::open(place.path().join("safe"), &hub_blobs::Key::generate().unwrap()).unwrap();
        let home = Settings::open(place.path().join("ai.json"), safe.clone(), OF_THE_HOME).unwrap();
        home.change(settings(&["Opus", "Haiku"], None)).unwrap();
        let (account, person) = (Uuid::now_v7(), Uuid::now_v7());
        let shelf = Shelf::new(place.path(), safe.clone(), false).unwrap();
        let own = shelf.open(account, person).unwrap();
        let taken = ["Opus", "Haiku"].map(str::to_owned).into();
        own.change(settings(&["Opus"], None), &taken).unwrap();
        // A change that comes back from the app changes no names.
        own.change(own.settings.shown(), &taken).unwrap();

        let file = std::fs::read_to_string(shelf.file(account, "")).unwrap();
        assert!(!file.contains("sk-secret"), "{file}");
        let wishes =
            |model: Option<&str>| Wishes { model: model.map(Into::into), own: Some(own.clone()), ..Wishes::default() };
        let line = |wishes: &Wishes| home.line_and_why(AiUse::Assistant, wishes);
        let first = |wishes: &Wishes| line(wishes).0.remove(0).choice;
        assert!(!first(&wishes(None)).own, "nobody pays without having chosen to");
        let (mine, by) = line(&wishes(Some("Opus (yours)")));
        assert!(mine[0].choice.own && by == ChosenBy::Default && mine[0].model.endpoint.api_key.is_some());
        // For everyone else there is no such model.
        assert_eq!(first(&Wishes { own: None, ..wishes(Some("Opus (yours)")) }).name, "Opus");
        // Small jobs stay with the home, unless there is nothing.
        assert!(!home.line(AiUse::Small, &wishes(None))[0].choice.own);
        home.change(AiSettings::default()).unwrap();
        assert!(first(&wishes(None)).own && home.line(AiUse::Small, &wishes(None))[0].choice.own);

        shelf.forget(account).unwrap();
        assert!(safe.names(&in_safe(account)).is_empty());
        assert!(!shelf.open(account, person).unwrap().settings.has_models());
    }

    #[test]
    fn nobody_reaches_into_the_computer_of_the_hub() {
        for (address, is_fine) in [
            ("http://localhost:11434/v1", false),
            ("http://127.0.0.1:5432", false),
            ("http://[::1]:80", false),
            ("http://[::ffff:127.0.0.1]:80", false),
            ("http://169.254.169.254/latest", false),
            ("http://0.0.0.0", false),
            ("http://192.168.1.20:11434/v1", true),
            ("https://openrouter.ai/api/v1", true),
        ] {
            assert_eq!(is_elsewhere(&settings(&[], Some(address)).providers[0]), is_fine, "{address}");
        }
    }
}
