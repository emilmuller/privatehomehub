//! A real model for the test home, for trying out what the AI is really like.
//!
//! The family moves in with the pretend one, which costs nothing and always does the same. The real one takes over when
//! everything is in its place and the pretend one has nothing left to do. It stays until somebody removes it in the
//! app, also when the home starts afresh.

use std::{net::SocketAddr, path::PathBuf};

use anyhow::Context;
use hub_client::{
    Hub, Session,
    protocol::ai::{AiModel, AiProtocol, AiProvider, AiSettings, ScheduleChange},
};

use crate::{family::PASSWORD, pretend_ai};

#[derive(clap::Args)]
pub struct RealAi {
    /// A file with a key for Claude. The home then uses real models. Never pass the key itself, because others can see
    /// the arguments of a program.
    #[arg(long, value_name = "FILE")]
    ai_key_file: Option<PathBuf>,

    #[arg(long, default_value = "claude-opus-5-6")]
    ai_model: String,

    /// For small jobs, such as deciding whether to speak up in a chat.
    #[arg(long, default_value = "claude-haiku-5-5")]
    ai_small: String,

    /// How many dollars it may cost in a month. 5 unless somebody has chosen something else.
    #[arg(long, value_name = "DOLLARS")]
    ai_limit: Option<u32>,
}

const USUAL_LIMIT: u32 = 5;

impl RealAi {
    /// Whether something about it was asked for just now.
    pub fn is_wanted(&self) -> bool {
        self.ai_key_file.is_some() || self.ai_limit.is_some()
    }

    /// Makes the hub use the real models, if there are any.
    pub async fn take_over(&self, hub: SocketAddr) -> anyhow::Result<()> {
        let hub = Hub::find(&format!("127.0.0.1:{}", hub.port())).await?;
        let owner = hub.sign_in("bob", PASSWORD).await.context("only Bob can change the AI")?;
        let done = self.change(&owner).await;
        owner.sign_out().await?;
        done
    }

    async fn change(&self, owner: &Session) -> anyhow::Result<()> {
        let ai = owner.ai();
        let mut settings = ai.settings().await?;
        let was_pretend = settings.providers.iter().any(|provider| provider.name == pretend_ai::NAME);
        if let Some(file) = &self.ai_key_file {
            let text = std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
            // People write a label in front of a key.
            let key = text.split_whitespace().rfind(|word| word.len() > 20).context("there is no key in that file")?;
            settings = self.settings(key.trim_start_matches('\u{feff}').to_owned());
        }
        if self.ai_limit.is_some() {
            settings.monthly_dollars = self.ai_limit;
        }
        pretend_ai::take_out(&mut settings);
        if settings.models.is_empty() {
            return Ok(());
        }
        // What the pretend one has begun would go on with the real one, which costs money for nothing.
        pretend_ai::rest(owner).await?;
        if was_pretend {
            // The same goes for its plans, which would cost something every day. Whoever wants to see one switches it on.
            let rests = ScheduleChange { enabled: Some(false), ..Default::default() };
            for schedule in ai.schedules().await?.into_iter().filter(|schedule| schedule.enabled) {
                ai.change_schedule(schedule.id, &rests).await?;
            }
        }
        ai.change_settings(&settings).await?;
        let limit =
            settings.monthly_dollars.map_or("without a limit".into(), |dollars| format!("up to ${dollars} a month"));
        tracing::info!("The AI is a real one now: {}, {limit}", settings.models[0].model);
        Ok(())
    }

    fn settings(&self, key: String) -> AiSettings {
        let provider = "Claude";
        let model = |name: &str, model: &str| AiModel {
            name: name.into(),
            provider: provider.into(),
            model: model.into(),
            context_window: 200_000,
            max_output: 32_000,
            effort: Default::default(),
            web_search: true,
            price: None,
        };
        let mut models = vec![model(&title(&self.ai_model), &self.ai_model)];
        if self.ai_small != self.ai_model {
            models.push(model(&title(&self.ai_small), &self.ai_small));
        }
        AiSettings {
            providers: vec![AiProvider {
                name: provider.into(),
                protocol: AiProtocol::Claude,
                address: None,
                key: Some(key),
                has_key: true,
            }],
            small_model: Some(title(&self.ai_small)),
            models,
            monthly_dollars: Some(USUAL_LIMIT),
            ..Default::default()
        }
    }
}

/// `claude-opus-5-6` is Claude Opus 5.6 for people.
fn title(model: &str) -> String {
    let (numbers, words): (Vec<&str>, Vec<&str>) =
        model.split('-').partition(|part| part.chars().all(|letter| letter.is_ascii_digit()));
    let words = words.iter().map(|word| word[..1].to_uppercase() + &word[1..]).collect::<Vec<_>>().join(" ");
    format!("{words} {}", numbers.join(".")).trim().to_owned()
}
