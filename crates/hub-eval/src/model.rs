use std::path::PathBuf;

use anyhow::Context;
use hub_ai::{Effort, Endpoint, Model, Protocol};
use hub_client::protocol::ai::{AiEffort, AiEmbeddings, AiModel, AiProtocol, AiProvider, AiSettings};

#[derive(clap::Args)]
pub struct ModelArgs {
    /// The provider's name for the model that does the tasks.
    #[arg(long)]
    model: String,

    /// The model that decides whether an answer is good. The same one when left out.
    #[arg(long)]
    judge: Option<String>,

    /// The model for small jobs, such as deciding whether to speak up in a chat. The one that does the tasks when left
    /// out. What it costs is not counted, because it costs next to nothing.
    #[arg(long)]
    small: Option<String>,

    #[arg(long, value_enum, default_value = "claude")]
    protocol: Speaks,

    /// Address of the server, such as `http://localhost:11434/v1`. The provider's own service when left out.
    #[arg(long)]
    address: Option<String>,

    /// A file with the key. Never pass the key itself, because others can see the arguments of a program.
    #[arg(long, value_name = "FILE")]
    key_file: Option<PathBuf>,

    #[arg(long, value_enum, default_value = "medium")]
    effort: HowMuch,

    #[arg(long, default_value_t = 200_000)]
    window: u32,

    #[arg(long, default_value_t = 32_000)]
    max_output: u32,

    /// A model at the same address that turns texts into vectors.
    #[arg(long)]
    embeddings: Option<String>,

    /// Dollars per million tokens: read, read again from the provider's memory, written. Known for current Claude
    /// models, free for models at an address of your own.
    #[arg(long, num_args = 3, value_names = ["INPUT", "CACHED", "OUTPUT"])]
    price: Option<Vec<f64>>,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Speaks {
    Claude,
    Openai,
    OpenaiChat,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum HowMuch {
    Low,
    Medium,
    High,
    Highest,
}

/// Dollars per million tokens.
#[derive(Debug, Clone, Copy)]
pub struct Price {
    pub input: f64,
    pub cached: f64,
    pub output: f64,
}

pub struct Models {
    /// What the hub is told.
    pub settings: AiSettings,
    pub price: Price,
    pub judge: Model,
    pub judge_price: Price,
}

impl ModelArgs {
    pub fn read(&self) -> anyhow::Result<Models> {
        let key = match &self.key_file {
            Some(file) => {
                let text = std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
                // People write a label in front of a key.
                let key = text.split_whitespace().rfind(|word| word.len() > 20);
                Some(key.context("there is no key in that file")?.trim_start_matches('\u{feff}').to_owned())
            }
            None => None,
        };
        let (protocol, asks) = match self.protocol {
            Speaks::Claude => (AiProtocol::Claude, Protocol::Claude),
            Speaks::Openai => (AiProtocol::OpenAi, Protocol::OpenAi),
            Speaks::OpenaiChat => (AiProtocol::OpenAiChat, Protocol::OpenAiChat),
        };
        let effort = match self.effort {
            HowMuch::Low => AiEffort::Low,
            HowMuch::Medium => AiEffort::Medium,
            HowMuch::High => AiEffort::High,
            HowMuch::Highest => AiEffort::Highest,
        };
        let provider = "Tested".to_owned();
        let settings = AiSettings {
            providers: vec![AiProvider {
                name: provider.clone(),
                protocol,
                address: self.address.clone(),
                has_key: key.is_some(),
                key: key.clone(),
            }],
            models: std::iter::once(("Tested", &self.model))
                .chain(self.small.as_ref().map(|small| ("Small", small)))
                .map(|(name, model)| AiModel {
                    name: name.into(),
                    provider: provider.clone(),
                    model: model.clone(),
                    context_window: self.window,
                    max_output: self.max_output,
                    effort,
                    web_search: false,
                })
                .collect(),
            small_model: self.small.is_some().then(|| "Small".into()),
            embeddings: self.embeddings.clone().map(|model| AiEmbeddings { provider, model }),
            ..AiSettings::default()
        };
        let judge = self.judge.as_ref().unwrap_or(&self.model);
        Ok(Models {
            settings,
            price: self.price(&self.model)?,
            judge_price: self.price(judge)?,
            judge: Model {
                endpoint: Endpoint { protocol: asks, base_url: self.address.clone(), api_key: key },
                name: judge.clone(),
                context_window: self.window,
                max_output: 4000,
                effort: Effort::Low,
                web_search: false,
            },
        })
    }

    fn price(&self, model: &str) -> anyhow::Result<Price> {
        if let Some([input, cached, output]) = self.price.as_deref() {
            return Ok(Price { input: *input, cached: *cached, output: *output });
        }
        if self.address.is_some() {
            return Ok(Price { input: 0.0, cached: 0.0, output: 0.0 });
        }
        let (input, cached, output) = match model {
            "claude-opus-5-6" => (4.0, 0.2, 20.0),
            "claude-sonnet-5-6" => (2.0, 0.1, 10.0),
            "claude-haiku-5-5" => (0.1, 0.01, 0.5),
            _ => anyhow::bail!("the price of {model} is not known, so give it with --price to keep to the budget"),
        };
        Ok(Price { input, cached, output })
    }
}
