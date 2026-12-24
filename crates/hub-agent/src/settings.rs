use std::{
    collections::HashSet,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use hub_ai::{Effort, Endpoint, Model, Price, Protocol};
use hub_protocol::ai::{AiChoice, AiEffort, AiModel, AiProtocol, AiProvider, AiSettings, HouseholdAutonomy};
use hub_safe::Safe;
use reqwest::Url;

use crate::standins::Candidate;

/// Room for everything the AI starts out with, its tools and some work, in tokens.
const MUCH: u32 = 60_000;

/// Enough for a lively day of schedules with small jobs, and too little for an expensive surprise.
const DAILY_TOKENS: u64 = 2_000_000;

/// Below this there is no room for instructions, tools and a conversation.
const SMALLEST_WINDOW: u32 = 12_000;

/// Which AI the hub uses. It lives in a file of its own and not in a database that an AI can change. The keys of the
/// providers are not in it but in the safe.
pub struct Settings {
    file: PathBuf,
    safe: Safe,
    current: RwLock<Arc<AiSettings>>,
}

impl Settings {
    pub fn open(file: PathBuf, safe: Safe) -> anyhow::Result<Self> {
        let mut current: AiSettings = match std::fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json)
                .map_err(|error| anyhow::anyhow!("{} is damaged: {error}", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => AiSettings::default(),
            Err(error) => return Err(error.into()),
        };
        let has_open_keys = current.providers.iter().any(|provider| provider.key.is_some());
        for provider in current.providers.iter_mut().filter(|provider| provider.key.is_none()) {
            match safe.get(&in_safe(provider)) {
                Ok(key) => provider.key = key.map(|key| key.to_string()),
                Err(error) => tracing::error!("There is no key for {} right now: {error}", provider.name),
            }
            provider.has_key = provider.key.is_some();
        }
        let settings = Self { file, safe, current: RwLock::default() };
        if has_open_keys {
            // Written before there was a safe.
            settings.write(&current)?;
            tracing::info!("The keys of the AI providers are in the safe now");
        }
        *settings.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(current);
        Ok(settings)
    }

    pub fn get(&self) -> Arc<AiSettings> {
        self.current.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The settings without the keys.
    pub fn shown(&self) -> AiSettings {
        let mut settings = (*self.get()).clone();
        for provider in &mut settings.providers {
            provider.has_key = provider.key.take().is_some();
        }
        settings.daily_tokens.get_or_insert(DAILY_TOKENS);
        settings
    }

    /// Keeps the key of a provider that comes without one but says that it has one.
    pub fn with_known_key(&self, mut provider: AiProvider) -> AiProvider {
        if provider.key.is_none() && provider.has_key {
            // A key only ever goes to the address it was entered for.
            let known = self.get();
            let same = known.providers.iter().find(|p| p.name == provider.name && p.address == provider.address);
            provider.key = same.and_then(|p| p.key.clone());
        }
        provider.key = provider.key.filter(|key| !key.trim().is_empty()).map(|key| key.trim().to_owned());
        provider.address = provider.address.filter(|address| !address.trim().is_empty());
        provider.has_key = provider.key.is_some();
        provider
    }

    /// The error says what a person has to correct.
    pub fn change(&self, mut new: AiSettings) -> Result<(), String> {
        new.providers = new.providers.into_iter().map(|provider| self.with_known_key(provider)).collect();
        // Whoever changes the models may have opened the page before this was changed.
        new.household = self.household();
        self.set(new)
    }

    pub fn household(&self) -> HouseholdAutonomy {
        self.get().household.clone()
    }

    pub fn set_household(&self, household: HouseholdAutonomy) -> Result<(), String> {
        self.set(AiSettings { household, ..(*self.get()).clone() })
    }

    fn set(&self, new: AiSettings) -> Result<(), String> {
        check(&new)?;
        self.write(&new).map_err(|error| format!("The settings couldn't be saved: {error}"))?;
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(new);
        Ok(())
    }

    /// The keys go first, so that there is never a provider without its key.
    fn write(&self, settings: &AiSettings) -> hub_safe::Result<()> {
        let mut settings = settings.clone();
        let mut keys = HashSet::new();
        for provider in &mut settings.providers {
            if let Some(key) = provider.key.take() {
                let name = in_safe(provider);
                if self.safe.get(&name).ok().flatten().is_none_or(|known| *known != key) {
                    self.safe.put(&name, &key)?;
                }
                keys.insert(name);
            }
        }
        write_file(&self.file, &serde_json::to_vec_pretty(&settings).map_err(std::io::Error::from)?)?;
        for old in self.safe.names(IN_SAFE).into_iter().filter(|name| !keys.contains(name)) {
            if let Err(error) = self.safe.remove(&old) {
                tracing::warn!("A key that nobody needs any more is still in the safe: {error}");
            }
        }
        Ok(())
    }

    /// The model with this name, or the default one.
    pub fn model(&self, name: Option<&str>) -> Option<Model> {
        self.line(name).into_iter().next().map(|(model, _)| model)
    }

    /// What people may know about the model with this name, or about the default one.
    pub fn choice(&self, name: Option<&str>) -> Option<AiChoice> {
        self.line(name).into_iter().next().map(|(_, choice)| choice)
    }

    pub fn choices(&self) -> Vec<AiChoice> {
        candidates(&self.get()).into_iter().map(|(_, choice)| choice).collect()
    }

    /// Who can work on something: the model with this name or else the default one, and after it those that step in for
    /// it. What was meant for a model at home stays there, so only others at home step in for that.
    pub fn line(&self, name: Option<&str>) -> Vec<Candidate> {
        let (settings, all) = self.both();
        let Some(chosen) = named(&all, name).or(all.first()) else { return Vec::new() };
        let standins = settings.standins.iter().filter_map(|name| named(&all, Some(name)));
        line_up(chosen.1.at_home, [chosen].into_iter().chain(standins))
    }

    /// Who does a small job that is about something meant for the model with this name, or else for the default one.
    pub fn small_line(&self, about: Option<&str>) -> Vec<Candidate> {
        let (settings, all) = self.both();
        let Some(chosen) = named(&all, about).or(all.first()) else { return Vec::new() };
        let small = named(&all, settings.small_model.as_deref());
        let standins = settings.standins.iter().filter_map(|name| named(&all, Some(name)));
        with_effort(Effort::Low, line_up(chosen.1.at_home, small.into_iter().chain(standins).chain([chosen])))
    }

    /// Who puts the notes in order: whoever does small jobs, if they can read that much at once.
    pub fn tidying_line(&self, about: Option<&str>) -> Vec<Candidate> {
        let small = self.small_line(about).into_iter().filter(|(model, _)| model.context_window >= MUCH);
        match with_effort(Effort::Medium, small.collect()) {
            line if line.is_empty() => self.line(about),
            line => line,
        }
    }

    /// The name of the model that does regular work which needs nobody better. None if that is the one that does everything.
    pub fn routine(&self, about: Option<&str>) -> Option<String> {
        let first = |line: Vec<Candidate>| line.into_iter().next().map(|(_, choice)| choice.name);
        let mut small = self.small_line(about);
        small.retain(|(model, _)| model.context_window >= MUCH);
        first(small).filter(|small| Some(small) != first(self.line(about)).as_ref())
    }

    /// Whether this is a small model that has a stronger one behind it.
    pub fn is_for_routine(&self, name: Option<&str>) -> bool {
        let settings = self.get();
        let first = settings.models.first().map(|model| &*model.name);
        name.is_some() && settings.small_model.as_deref() == name && first != name
    }

    /// Who searches the web for the others: the small one if it can, because there is a lot to read.
    pub fn searching_line(&self) -> Vec<Candidate> {
        let (settings, all) = self.both();
        let small = named(&all, settings.small_model.as_deref());
        let standins = settings.standins.iter().filter_map(|name| named(&all, Some(name)));
        let line = line_up(false, small.into_iter().chain(all.first()).chain(standins));
        with_effort(Effort::Medium, line.into_iter().filter(|(model, _)| model.web_search).collect())
    }

    fn both(&self) -> (Arc<AiSettings>, Vec<Candidate>) {
        let settings = self.get();
        let all = candidates(&settings);
        (settings, all)
    }

    /// Where to turn texts into vectors, and the model that does it.
    pub fn embeddings(&self) -> Option<(Endpoint, String)> {
        let settings = self.get();
        let embeddings = settings.embeddings.as_ref()?;
        let provider = settings.providers.iter().find(|provider| provider.name == embeddings.provider)?;
        Some((endpoint(provider), embeddings.model.clone()))
    }

    /// In dollars.
    pub fn monthly_limit(&self) -> Option<u32> {
        self.get().monthly_dollars
    }

    pub fn daily_tokens(&self) -> u64 {
        self.get().daily_tokens.unwrap_or(DAILY_TOKENS)
    }
}

/// Whether this address belongs to a computer at home. Names that only a home network knows count, and so do the
/// addresses that Tailscale gives to somebody's own devices.
fn is_at_home(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else { return false };
    let is_own = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    let Some(host) = url.host_str() else { return false };
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_lowercase();
    match host.parse() {
        Ok(ip) => is_own(ip),
        Err(_) => {
            !host.contains('.')
                || [".local", ".lan", ".home", ".home.arpa", ".internal"].iter().any(|end| host.ends_with(end))
        }
    }
}

/// What the secrets of this crate begin with in the safe.
const IN_SAFE: &str = "ai/";

/// Contains the address, because a key only ever goes to the one it was entered for.
fn in_safe(provider: &AiProvider) -> String {
    format!("{IN_SAFE}{} at {}", provider.name, provider.address.as_deref().unwrap_or("its usual address"))
}

/// Replaces a file that only the hub may read.
pub fn write_file(file: &Path, content: &[u8]) -> std::io::Result<()> {
    // On Windows, a virus scanner that looks at the last version keeps it from being replaced for a moment.
    for pause in [10, 40, 160] {
        match replace_file(file, content) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(pause));
            }
            other => return other,
        }
    }
    replace_file(file, content)
}

fn replace_file(file: &Path, content: &[u8]) -> std::io::Result<()> {
    // Written under another name first, so a power cut cannot leave half a file behind.
    let new = file.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut open = options.open(&new)?;
    open.write_all(content)?;
    open.sync_all()?;
    drop(open);
    std::fs::rename(&new, file)
}

fn candidates(settings: &AiSettings) -> Vec<Candidate> {
    let candidate = |model: &AiModel| {
        let provider = settings.providers.iter().find(|provider| provider.name == model.provider)?;
        let choice = AiChoice {
            name: model.name.clone(),
            model: model.model.clone(),
            provider: model.provider.clone(),
            at_home: provider.address.as_deref().is_some_and(is_at_home),
        };
        Some((resolve(provider, model), choice))
    };
    settings.models.iter().filter_map(candidate).collect()
}

fn named<'a>(all: &'a [Candidate], name: Option<&str>) -> Option<&'a Candidate> {
    all.iter().find(|(_, choice)| Some(choice.name.as_str()) == name)
}

/// Everybody once.
fn line_up<'a>(only_at_home: bool, order: impl Iterator<Item = &'a Candidate>) -> Vec<Candidate> {
    let mut line: Vec<Candidate> = Vec::new();
    for candidate in order.filter(|(_, choice)| choice.at_home || !only_at_home) {
        if named(&line, Some(&candidate.1.name)).is_none() {
            line.push(candidate.clone());
        }
    }
    line
}

fn with_effort(effort: Effort, line: Vec<Candidate>) -> Vec<Candidate> {
    line.into_iter().map(|(model, choice)| (Model { effort, ..model }, choice)).collect()
}

fn resolve(provider: &AiProvider, model: &AiModel) -> Model {
    Model {
        endpoint: endpoint(provider),
        name: model.model.clone(),
        context_window: model.context_window,
        max_output: model.max_output,
        effort: match model.effort {
            AiEffort::Low => Effort::Low,
            AiEffort::Medium => Effort::Medium,
            AiEffort::High => Effort::High,
            AiEffort::Highest => Effort::XHigh,
        },
        web_search: model.web_search,
        price: model.price.map(|price| Price { input: price.input, cached: price.cached, output: price.output }),
    }
}

pub fn endpoint(provider: &AiProvider) -> Endpoint {
    Endpoint {
        protocol: match provider.protocol {
            AiProtocol::Claude => Protocol::Claude,
            AiProtocol::OpenAi => Protocol::OpenAi,
            AiProtocol::OpenAiChat => Protocol::OpenAiChat,
        },
        base_url: provider.address.clone(),
        api_key: provider.key.clone(),
    }
}

fn check(settings: &AiSettings) -> Result<(), String> {
    let mut names = HashSet::new();
    for provider in &settings.providers {
        if provider.name.trim().is_empty() || !names.insert(&provider.name) {
            return Err("Each provider needs a unique name".into());
        }
        if let Some(address) = &provider.address
            && !reqwest::Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        {
            return Err(format!("{address} isn't a web address"));
        }
    }
    let known = |name: &String| names.contains(name);
    let mut models = HashSet::new();
    for model in &settings.models {
        if model.name.trim().is_empty() || !models.insert(&model.name) {
            return Err("Each model needs a unique name".into());
        }
        if !known(&model.provider) {
            return Err(format!("{} belongs to a provider that isn't set up", model.name));
        }
        if model.context_window < SMALLEST_WINDOW {
            return Err(format!("{} needs a context window of at least {SMALLEST_WINDOW} tokens", model.name));
        }
        if model.max_output < 1000 || model.max_output > model.context_window / 2 {
            return Err(format!(
                "The maximum output of {} must be between 1000 tokens and half of its context window",
                model.name
            ));
        }
        if model
            .price
            .is_some_and(|price| [price.input, price.cached, price.output].iter().any(|dollars| *dollars < 0.))
        {
            return Err(format!("The price of {} can't be negative", model.name));
        }
    }
    if settings.small_model.as_ref().is_some_and(|name| !models.contains(name)) {
        return Err("The model for small tasks isn't in the list".into());
    }
    if settings.standins.iter().any(|name| !models.contains(name)) {
        return Err("A fallback model isn't in the list".into());
    }
    if settings.embeddings.as_ref().is_some_and(|embeddings| !known(&embeddings.provider)) {
        return Err("The embedding model belongs to a provider that isn't set up".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_into_the_safe() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("ai.json");
        let recovery = hub_blobs::Key::generate().unwrap();
        let open = || {
            let safe = Safe::open(place.path().join("safe"), &recovery).unwrap();
            Settings::open(file.clone(), safe).unwrap()
        };
        let key = |settings: &Settings| settings.get().providers[0].key.clone();
        let provider = AiProvider {
            name: "Claude".into(),
            protocol: AiProtocol::Claude,
            address: None,
            key: Some("sk-secret".into()),
            has_key: true,
        };
        let old = AiSettings { providers: vec![provider], ..AiSettings::default() };
        std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();

        assert_eq!(key(&open()).as_deref(), Some("sk-secret"));
        assert!(!std::fs::read_to_string(&file).unwrap().contains("sk-secret"));
        let settings = open();
        assert_eq!(key(&settings).as_deref(), Some("sk-secret"));

        // The app sends the settings back without the key.
        settings.change(settings.shown()).unwrap();
        assert_eq!(key(&open()).as_deref(), Some("sk-secret"));
        let mut elsewhere = settings.shown();
        elsewhere.providers[0].address = Some("https://example.com".into());
        settings.change(elsewhere).unwrap();
        assert_eq!(key(&open()), None);
        assert!(open().safe.names(IN_SAFE).is_empty());
    }
}

#[cfg(test)]
mod lines {
    use super::*;

    /// Two models outside, two at home.
    fn settings(small: &str, standins: &[&str]) -> Settings {
        let provider = |name: &str, address: Option<&str>| AiProvider {
            name: name.into(),
            protocol: AiProtocol::OpenAiChat,
            address: address.map(Into::into),
            key: None,
            has_key: false,
        };
        let model = |name: &str, provider: &str| AiModel {
            name: name.into(),
            provider: provider.into(),
            model: name.to_lowercase(),
            context_window: 100_000,
            max_output: 8000,
            effort: AiEffort::High,
            web_search: false,
            price: None,
        };
        let current = AiSettings {
            providers: vec![provider("Claude", None), provider("Basement", Some("http://basement:11434/v1"))],
            models: vec![
                model("Opus", "Claude"),
                model("Haiku", "Claude"),
                model("Big", "Basement"),
                model("Little", "Basement"),
            ],
            small_model: Some(small.into()),
            standins: standins.iter().map(ToString::to_string).collect(),
            ..AiSettings::default()
        };
        check(&current).unwrap();
        let place = tempfile::tempdir().unwrap();
        let safe = Safe::open(place.path().join("safe"), &hub_blobs::Key::generate().unwrap()).unwrap();
        Settings { file: place.path().join("ai.json"), safe, current: RwLock::new(Arc::new(current)) }
    }

    fn names(line: Vec<Candidate>) -> Vec<String> {
        line.into_iter().map(|(_, choice)| choice.name).collect()
    }

    #[test]
    fn what_was_meant_for_a_model_at_home_stays_at_home() {
        let settings = settings("Haiku", &["Haiku", "Little", "Opus"]);
        assert_eq!(names(settings.line(None)), ["Opus", "Haiku", "Little"]);
        assert_eq!(names(settings.line(Some("Haiku"))), ["Haiku", "Little", "Opus"]);
        assert_eq!(names(settings.line(Some("Big"))), ["Big", "Little"]);
        // Finding a title means reading what was said.
        assert_eq!(names(settings.small_line(None)), ["Haiku", "Little", "Opus"]);
        assert_eq!(names(settings.small_line(Some("Big"))), ["Little", "Big"]);
        assert_eq!(names(settings.tidying_line(Some("Big"))), ["Little", "Big"]);
    }

    #[test]
    fn nobody_steps_in_unless_the_owner_wants_it() {
        let settings = settings("Haiku", &[]);
        assert_eq!(names(settings.line(None)), ["Opus"]);
        assert_eq!(names(settings.small_line(None)), ["Haiku", "Opus"]);
        assert_eq!(names(settings.line(Some("Little"))), ["Little"]);
    }
}

#[cfg(test)]
mod at_home {
    use super::is_at_home;

    #[test]
    fn addresses_at_home() {
        for address in [
            "http://localhost:11434/v1",
            "http://192.168.1.20:8080",
            "http://[::1]:1234/v1",
            "http://basement:11434/v1",
            "http://basement.local/v1",
            "http://100.101.2.3:11434/v1",
        ] {
            assert!(is_at_home(address), "{address}");
        }
        for address in ["https://api.example.com/v1", "http://8.8.8.8/v1", "http://100.200.1.1", "nonsense"] {
            assert!(!is_at_home(address), "{address}");
        }
    }
}
