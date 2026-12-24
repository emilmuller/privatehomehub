//! Which of the many models of a provider are worth showing, and which one to suggest.

use hub_client::protocol::ai::{AiEmbeddings, AiModel, AiOffer, AiProtocol, AiProvider, AiSettings};

/// The AI reads everything again at every step. More than this costs more than it helps, so the oldest part of a
/// conversation is summed up from there on.
const MOST_ROOM: u32 = 300_000;
const LONGEST_ANSWER: u32 = 64_000;

/// What to assume when a service does not say how much its models can read.
const ROOM_ONLINE: u32 = 256_000;

/// The models somebody can talk to, best first.
pub fn to_talk(protocol: AiProtocol, offers: &[AiOffer]) -> Vec<AiOffer> {
    let mut models: Vec<_> = offers.iter().filter(|offer| talks(protocol, &offer.model)).cloned().collect();
    // Claude and programs at home have a good order of their own.
    if protocol == AiProtocol::OpenAi {
        models.sort_by(|a, b| version(&b.model).total_cmp(&version(&a.model)).then_with(|| a.model.cmp(&b.model)));
    }
    models
}

fn talks(protocol: AiProtocol, model: &str) -> bool {
    /// Parts of names of models that do something else, or that are older copies of one in the list.
    const OTHERS: [&str; 11] =
        ["audio", "realtime", "image", "transcribe", "tts", "search", "embed", "instruct", "moderation", "live", "-20"];
    match protocol {
        AiProtocol::Claude => true,
        AiProtocol::OpenAi => model.starts_with("gpt-") && !OTHERS.iter().any(|other| model.contains(other)),
        AiProtocol::OpenAiChat => !is_for_meaning(model),
    }
}

fn is_for_meaning(model: &str) -> bool {
    let model = model.to_lowercase();
    ["embed", "bge-", "minilm"].iter().any(|part| model.contains(part))
}

/// 6.2 for `gpt-6.2-sol`.
fn version(model: &str) -> f32 {
    model.split('-').nth(1).and_then(|version| version.parse().ok()).unwrap_or(0.)
}

/// The place of the first model with one of these words in its name.
fn named(models: &[AiOffer], words: &[&str]) -> Option<usize> {
    words.iter().find_map(|word| models.iter().position(|offer| offer.model.contains(word)))
}

/// The one to suggest: strong, and not the most expensive one.
pub fn best(protocol: AiProtocol, models: &[AiOffer]) -> usize {
    match protocol {
        AiProtocol::Claude => named(models, &["opus", "sonnet"]),
        AiProtocol::OpenAi => named(models, &["-sol"]),
        AiProtocol::OpenAiChat => None,
    }
    .unwrap_or(0)
}

/// A cheap and fast one for small jobs, if there is one.
pub fn small(protocol: AiProtocol, models: &[AiOffer]) -> Option<usize> {
    match protocol {
        AiProtocol::Claude => named(models, &["haiku"]),
        AiProtocol::OpenAi => named(models, &["-luna", "-mini"]),
        AiProtocol::OpenAiChat => None,
    }
}

/// A name for people.
pub fn title(offer: &AiOffer) -> String {
    if let Some(title) = &offer.title {
        return title.clone();
    }
    let name = offer.model.rsplit(['/', '\\']).next().unwrap_or(&offer.model);
    let name = name.strip_suffix(".gguf").unwrap_or(name);
    if let Some(name) = name.strip_prefix("gpt-") {
        let mut parts = name.split('-');
        let version = parts.next().unwrap_or_default();
        return parts
            .fold(format!("GPT-{version}"), |title, part| format!("{title} {}", hub_app::words::capital(part)));
    }
    hub_app::words::capital(name)
}

/// What a new model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// It answers unless somebody picks another one. The one that did so far steps in for it.
    First,
    /// It steps in when others do not answer.
    Standin,
    /// People can pick it.
    Choice,
}

/// Adds a model to the settings. `room` is for when the provider does not say how much the model can read.
pub fn add(
    settings: &mut AiSettings,
    provider: &AiProvider,
    offers: &[AiOffer],
    chosen: &AiOffer,
    room: Option<u32>,
    purpose: Purpose,
) {
    let purpose = if settings.models.is_empty() { Purpose::First } else { purpose };
    let mut provider = provider.clone();
    // Two programs may have the same name, such as Ollama on two computers.
    let taken = |name: &str| {
        settings.providers.iter().any(|other| other.name == name && other.address.as_ref() != provider.address.as_ref())
    };
    if taken(&provider.name) {
        let named = (2..).map(|number| format!("{} {number}", provider.name)).find(|name| !taken(name));
        provider.name = named.unwrap_or_default();
    }
    settings.providers.retain(|other| other.name != provider.name);
    settings.providers.push(provider.clone());

    let models = to_talk(provider.protocol, offers);
    let model = |offer: &AiOffer| {
        let known = offer.context_window.or(room).unwrap_or(ROOM_ONLINE);
        let context_window = known.min(MOST_ROOM);
        let most = LONGEST_ANSWER.min(context_window / 4).max(1000);
        AiModel {
            name: title(offer),
            provider: provider.name.clone(),
            model: offer.model.clone(),
            context_window,
            max_output: offer.max_output.map_or(most, |max| max.min(most)),
            effort: Default::default(),
            // Only the providers' own services have one.
            web_search: provider.protocol != AiProtocol::OpenAiChat && provider.address.is_none(),
            price: offer.price,
        }
    };
    let mut new = model(chosen);
    if settings.models.iter().any(|other| other.name == new.name && other.provider != new.provider) {
        new.name = format!("{} ({})", new.name, new.provider);
    }
    let name = new.name.clone();
    let known = settings.models.iter().position(|other| other.name == name);
    let first = settings.models.first().map(|model| model.name.clone()).filter(|first| *first != name);
    settings.models.retain(|other| other.name != name);
    match purpose {
        Purpose::First => settings.models.insert(0, new),
        // One that is set up again stays where it was.
        _ => settings.models.insert(known.unwrap_or(settings.models.len()).min(settings.models.len()), new),
    }
    match purpose {
        Purpose::First => {
            settings.standins.retain(|standin| *standin != name);
            settings.standins.splice(0..0, first.filter(|first| !settings.standins.contains(first)));
        }
        Purpose::Standin => step_in(settings, name),
        Purpose::Choice => {}
    }
    if settings.small_model.is_none()
        && let Some(small) = small(provider.protocol, &models).and_then(|index| models.get(index))
    {
        let small = model(small);
        settings.small_model = Some(small.name.clone());
        if !settings.models.iter().any(|other| other.name == small.name) {
            step_in(settings, small.name.clone());
            settings.models.push(small);
        }
    }
    if settings.embeddings.is_none() {
        let wanted = |offer: &&AiOffer| match provider.protocol {
            AiProtocol::Claude => false,
            AiProtocol::OpenAi => offer.model == "text-embedding-3-small",
            AiProtocol::OpenAiChat => is_for_meaning(&offer.model),
        };
        settings.embeddings = offers
            .iter()
            .find(wanted)
            .map(|offer| AiEmbeddings { provider: provider.name.clone(), model: offer.model.clone() });
    }
}

/// Lets a model step in for others, after those that already do. The one for small jobs is not as good as the others, so
/// it stays the last one.
pub fn step_in(settings: &mut AiSettings, name: String) {
    if settings.standins.contains(&name) {
        return;
    }
    let small = settings.standins.iter().position(|standin| Some(standin) == settings.small_model.as_ref());
    settings.standins.insert(small.unwrap_or(settings.standins.len()), name);
}

/// Takes a model out, and everything that only it needed.
pub fn remove(settings: &mut AiSettings, name: &str) {
    settings.models.retain(|model| model.name != name);
    settings.standins.retain(|standin| standin != name);
    if settings.small_model.as_deref() == Some(name) {
        settings.small_model = None;
    }
    let models = &settings.models;
    settings.providers.retain(|provider| models.iter().any(|model| model.provider == provider.name));
    let providers = &settings.providers;
    if settings.embeddings.as_ref().is_some_and(|used| providers.iter().all(|provider| provider.name != used.provider))
    {
        settings.embeddings = None;
    }
}
