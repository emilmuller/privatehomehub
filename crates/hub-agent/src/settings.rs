use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use hub_ai::{Effort, Endpoint, Model, Protocol};
use hub_protocol::ai::{AiEffort, AiModel, AiProtocol, AiProvider, AiSettings};

/// Enough for a lively day of schedules with small jobs, and too little for an expensive surprise.
const DAILY_TOKENS: u64 = 2_000_000;

/// Below this there is no room for instructions, tools and a conversation.
const SMALLEST_WINDOW: u32 = 12_000;

/// Which AI the hub uses. Holds the keys of the providers, so it lives in a file of its own and not in a database that
/// is copied around or that an AI can read.
pub struct Settings {
    file: PathBuf,
    current: RwLock<Arc<AiSettings>>,
}

impl Settings {
    pub fn open(file: PathBuf) -> anyhow::Result<Self> {
        let current = match std::fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json)
                .map_err(|error| anyhow::anyhow!("{} is damaged: {error}", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => AiSettings::default(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self { file, current: RwLock::new(Arc::new(current)) })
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

    fn write(&self, settings: &AiSettings) -> std::io::Result<()> {
        write_file(&self.file, &serde_json::to_vec_pretty(settings)?)
    }

    /// The model with this name, or the default one.
    pub fn model(&self, name: Option<&str>) -> Option<Model> {
        let settings = self.get();
        let named = name.and_then(|name| settings.models.iter().find(|model| model.name == name));
        resolve(&settings, named.or(settings.models.first())?)
    }

    pub fn small_model(&self) -> Option<Model> {
        self.model(self.get().small_model.as_deref()).map(|model| Model { effort: Effort::Low, ..model })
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

/// Replaces a file that only the hub may read.
pub fn write_file(file: &Path, content: &[u8]) -> std::io::Result<()> {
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
