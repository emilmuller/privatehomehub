//! Where an AI can come from.

use hub_protocol::ai::{AiProtocol, AiProvider};

/// The name of a provider that somebody added without a name, by its address at home.
pub const OWN_COMPUTER: &str = "Your own computer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Claude,
    OpenAi,
    Home,
    Other,
}

impl Source {
    pub const ALL: [Self; 4] = [Self::Claude, Self::OpenAi, Self::Home, Self::Other];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
            Self::Home => "Local AI",
            Self::Other => "Other provider",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Claude => "Made by Anthropic. Great at complex tasks. Pay as you go.",
            Self::OpenAi => "Made by OpenAI, the company behind ChatGPT. Pay as you go.",
            Self::Home => {
                "Runs on your own computer. Free, and nothing is sent to the cloud, except by Ollama's cloud models."
            }
            Self::Other => "Gemini, OpenRouter, Mistral, DeepSeek or any compatible API.",
        }
    }

    pub fn protocol(self) -> AiProtocol {
        match self {
            Self::Claude => AiProtocol::Claude,
            Self::OpenAi => AiProtocol::OpenAi,
            Self::Home | Self::Other => AiProtocol::OpenAiChat,
        }
    }

    /// Where a key comes from.
    pub fn keys(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("https://platform.claude.com/settings/keys"),
            Self::OpenAi => Some("https://platform.openai.com/api-keys"),
            Self::Home | Self::Other => None,
        }
    }
}

/// A service that many people use, so nobody has to look up its address. All of them speak like OpenAI used to.
pub struct Service {
    pub name: &'static str,
    pub address: &'static str,
    pub keys: &'static str,
    /// How much its models can read, for those that do not say it themselves.
    pub room: Option<u32>,
}

pub const SERVICES: [Service; 4] = [
    Service {
        name: "Gemini",
        address: "https://generativelanguage.googleapis.com/v1beta/openai",
        keys: "https://aistudio.google.com/apikey",
        room: Some(1_000_000),
    },
    Service {
        name: "OpenRouter",
        address: "https://openrouter.ai/api/v1",
        keys: "https://openrouter.ai/settings/keys",
        room: None,
    },
    Service {
        name: "Mistral",
        address: "https://api.mistral.ai/v1",
        keys: "https://console.mistral.ai/api-keys",
        room: None,
    },
    Service {
        name: "DeepSeek",
        address: "https://api.deepseek.com",
        keys: "https://platform.deepseek.com/api_keys",
        room: Some(128_000),
    },
];

/// What services speak, with the words that their manuals use for it.
pub const LANGUAGES: [(AiProtocol, &str, &str); 3] = [
    (AiProtocol::OpenAiChat, "Chat Completions", "Supported by most providers"),
    (AiProtocol::OpenAi, "Responses", "OpenAI's newer API"),
    (AiProtocol::Claude, "Messages", "Anthropic's API"),
];

/// Whether it is a program on a computer at home, which can still pass everything on. Nothing outside of the home can be
/// reached without encryption.
pub fn is_at_home(provider: &AiProvider) -> bool {
    provider.address.as_ref().is_some_and(|address| address.starts_with("http://"))
}

pub fn runs_at_home(provider: &AiProvider) -> bool {
    is_at_home(provider) && !provider.passes_on
}

/// Where this one is from.
pub fn source_of(provider: &AiProvider) -> Source {
    match (provider.protocol, &provider.address) {
        (AiProtocol::Claude, None) => Source::Claude,
        (AiProtocol::OpenAi, None) => Source::OpenAi,
        (_, Some(address)) if address.starts_with("http://") => Source::Home,
        _ => Source::Other,
    }
}

/// People leave out the parts of an address that are always the same.
pub fn complete(address: &str) -> String {
    let address = address.trim_end_matches('/');
    let address = if address.contains("://") { address.to_owned() } else { format!("http://{address}") };
    let has_path = address.split_once("://").is_some_and(|(_, rest)| rest.contains('/'));
    if has_path { address } else { format!("{address}/v1") }
}

/// What somebody typed about a provider, without what is empty.
#[derive(Debug, Clone, Default)]
pub struct Typed {
    pub name: Option<String>,
    pub address: Option<String>,
    pub key: Option<String>,
}

/// Whether somebody has to type where it is. `service` is the known one that they picked, if they did.
pub fn needs_address(source: Source, service: Option<&Service>) -> bool {
    source == Source::Home || (source == Source::Other && service.is_none())
}

/// A provider that the home does not use yet. None as long as something is missing. `protocol` counts where nothing else
/// says it, and `at_home` are the programs that the hub has found.
pub fn connect(
    source: Source,
    service: Option<&Service>,
    protocol: AiProtocol,
    typed: Typed,
    at_home: &[AiProvider],
) -> Option<AiProvider> {
    let (name, protocol, address) = match (source, service) {
        (Source::Home, _) => {
            let address = complete(&typed.address?);
            let known = at_home.iter().find(|known| known.address.as_ref() == Some(&address));
            let name = known.map_or_else(|| OWN_COMPUTER.to_owned(), |known| known.name.clone());
            (name, source.protocol(), Some(address))
        }
        (Source::Other, Some(service)) => {
            (service.name.to_owned(), source.protocol(), Some(service.address.to_owned()))
        }
        (Source::Other, None) => {
            let address = complete(&typed.address?);
            let host = address.split("://").nth(1).and_then(|rest| rest.split(['/', ':']).next());
            (typed.name.or(host.map(str::to_owned))?, protocol, Some(address))
        }
        _ => (source.name().to_owned(), source.protocol(), None),
    };
    let has_key = typed.key.is_some();
    let provider = AiProvider { name, protocol, address, key: typed.key, has_key, account: None, passes_on: false };
    Some(provider).filter(|_| has_key || needs_address(source, service))
}

/// The same provider with another address or key. None as long as nothing is different.
pub fn renew(provider: &AiProvider, typed: Typed) -> Option<AiProvider> {
    let address = match &provider.address {
        Some(_) => Some(complete(&typed.address?)),
        None => None,
    };
    let has_key = typed.key.is_some();
    // A key only ever goes to the address it was entered for.
    let keeps_key = provider.has_key && address == provider.address;
    let is_same = address == provider.address && !has_key;
    let provider = AiProvider { address, key: typed.key, has_key: has_key || keeps_key, ..provider.clone() };
    Some(provider).filter(|_| !is_same)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_stays_with_its_address() {
        let typed = |address: &str, key: Option<&str>| Typed {
            address: Some(address.into()),
            key: key.map(str::to_owned),
            ..Typed::default()
        };
        assert!(connect(Source::Claude, None, AiProtocol::Claude, Typed::default(), &[]).is_none());
        let other =
            |key| connect(Source::Other, None, AiProtocol::OpenAiChat, typed("https://ai.example/v2", key), &[]);
        assert!(other(None).is_some_and(|provider| provider.name == "ai.example" && !provider.has_key));

        let known = AiProvider { key: None, ..other(Some("secret")).unwrap() };
        assert!(renew(&known, typed("https://ai.example/v2/", None)).is_none(), "nothing is different");
        let moved = renew(&known, typed("https://elsewhere.example/v2", None)).unwrap();
        assert!(!moved.has_key, "the other address must not get the key");
        assert!(renew(&known, typed("https://ai.example/v2", Some("new"))).unwrap().has_key);
    }

    #[test]
    fn an_address_may_be_short() {
        assert_eq!(complete("192.168.1.20:11434"), "http://192.168.1.20:11434/v1");
        assert_eq!(complete("https://ai.example/v2/"), "https://ai.example/v2");
    }
}
