use std::{
    collections::HashSet,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use hub_ai::{Effort, Endpoint, Model, Protocol};
use hub_protocol::ai::{AiChoice, AiEffort, AiModel, AiProtocol, AiProvider, AiSettings};
use hub_safe::Safe;
use reqwest::Url;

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
        check(&new)?;
        self.write(&new).map_err(|error| format!("The settings could not be saved: {error}"))?;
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
        let settings = self.get();
        let named = name.and_then(|name| settings.models.iter().find(|model| model.name == name));
        resolve(&settings, named.or(settings.models.first())?)
    }

    /// What people may know about the model with this name, or about the default one.
    pub fn choice(&self, name: Option<&str>) -> Option<AiChoice> {
        let choices = self.choices();
        let named = name.and_then(|name| choices.iter().find(|choice| choice.name == name));
        named.or(choices.first()).cloned()
    }

    pub fn choices(&self) -> Vec<AiChoice> {
        let settings = self.get();
        let choice = |model: &AiModel| {
            let provider = settings.providers.iter().find(|provider| provider.name == model.provider);
            AiChoice {
                name: model.name.clone(),
                model: model.model.clone(),
                provider: model.provider.clone(),
                at_home: provider.and_then(|provider| provider.address.as_deref()).is_some_and(is_at_home),
            }
        };
        settings.models.iter().map(choice).collect()
    }

    pub fn small_model(&self) -> Option<Model> {
        self.model(self.get().small_model.as_deref()).map(|model| Model { effort: Effort::Low, ..model })
    }

    /// Who puts the notes in order: the small model, if it can read that much at once.
    pub fn tidier(&self) -> Option<(Model, AiChoice)> {
        let model = self.small_model().filter(|model| model.context_window >= 60_000)?;
        let choice = self.choice(self.get().small_model.as_deref())?;
        Some((Model { effort: Effort::Medium, ..model }, choice))
    }

    /// Who searches the web for the others: the small one if it can, because there is a lot to read.
    pub fn searcher(&self) -> Option<Model> {
        let small = self.small_model().map(|model| Model { effort: Effort::Medium, ..model });
        small.into_iter().chain(self.model(None)).find(|model| model.web_search)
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

fn resolve(settings: &AiSettings, model: &AiModel) -> Option<Model> {
    let provider = settings.providers.iter().find(|provider| provider.name == model.provider)?;
    Some(Model {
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
    })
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
            return Err("Every provider needs a name of its own".into());
        }
        if let Some(address) = &provider.address
            && !reqwest::Url::parse(address).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        {
            return Err(format!("{address} is not a web address"));
        }
    }
    let known = |name: &String| names.contains(name);
    let mut models = HashSet::new();
    for model in &settings.models {
        if model.name.trim().is_empty() || !models.insert(&model.name) {
            return Err("Every model needs a name of its own".into());
        }
        if !known(&model.provider) {
            return Err(format!("{} belongs to a provider that is not set up", model.name));
        }
        if model.context_window < SMALLEST_WINDOW {
            return Err(format!("{} needs room for at least {SMALLEST_WINDOW} tokens to be useful", model.name));
        }
        if model.max_output < 1000 || model.max_output > model.context_window / 2 {
            return Err(format!(
                "The longest answer of {} must be between 1000 tokens and half of its room",
                model.name
            ));
        }
    }
    if settings.small_model.as_ref().is_some_and(|name| !models.contains(name)) {
        return Err("The model for small jobs is not in the list".into());
    }
    if settings.embeddings.as_ref().is_some_and(|embeddings| !known(&embeddings.provider)) {
        return Err("The model for searching belongs to a provider that is not set up".into());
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
