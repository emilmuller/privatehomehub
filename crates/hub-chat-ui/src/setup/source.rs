//! Where an AI can come from.

use hub_client::protocol::ai::AiProtocol;
use hub_ui::Icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Claude,
    OpenAi,
    Home,
    Other,
}

impl Source {
    pub const ALL: [Self; 4] = [Self::Claude, Self::OpenAi, Self::Home, Self::Other];

    pub fn icon(self) -> Icon {
        match self {
            Self::Claude => Icon::Sparkle,
            Self::OpenAi => Icon::Globe,
            Self::Home => Icon::Home,
            Self::Other => Icon::Cloud,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
            Self::Home => "One at home",
            Self::Other => "Another service",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Self::Claude => "From Anthropic. Very good at getting things done. You pay for what you use.",
            Self::OpenAi => "The makers of ChatGPT. You pay for what you use.",
            Self::Home => "Runs on a computer of your own. It's free, and nothing you say leaves your home.",
            Self::Other => "Gemini, OpenRouter, Mistral, DeepSeek, or anything else that has an address.",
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
pub(super) struct Service {
    pub name: &'static str,
    pub address: &'static str,
    pub keys: &'static str,
    /// How much its models can read, for those that do not say it themselves.
    pub room: Option<u32>,
}

pub(super) const SERVICES: [Service; 4] = [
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
pub(super) const LANGUAGES: [(AiProtocol, &str, &str); 3] = [
    (AiProtocol::OpenAiChat, "Chat Completions", "Almost every service and program knows this one"),
    (AiProtocol::OpenAi, "Responses", "The newer one of OpenAI"),
    (AiProtocol::Claude, "Messages", "The one of Claude"),
];
