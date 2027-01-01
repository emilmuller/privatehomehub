//! Which of the many models of a provider are worth showing, and which one to suggest.

pub mod costs;
pub mod picker;
pub mod sources;
pub mod troubles;
pub mod uses;

use hub_protocol::ai::{AiChoice, AiEffort, AiModel, AiOffer, AiProtocol, AiProvider, AiSettings};
use hub_words::and;

use sources::OWN_COMPUTER;

/// The AI reads everything again at every step. More than this costs more than it helps, so the oldest part of a
/// conversation is summed up from there on.
const MOST_ROOM: u32 = 300_000;
const LONGEST_ANSWER: u32 = 64_000;

/// What to assume when a service does not say how much its models can read.
const ROOM_ONLINE: u32 = 256_000;

/// The models somebody can talk to, best first.
pub fn to_talk(provider: &AiProvider, offers: &[AiOffer]) -> Vec<AiOffer> {
    // A subscription only lists what people can talk to, best first.
    if provider.account.is_some() {
        return offers.to_vec();
    }
    let protocol = provider.protocol;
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

/// Whether it turns texts into numbers and does not talk.
pub fn is_for_meaning(model: &str) -> bool {
    let model = model.to_lowercase();
    ["embed", "bge-", "minilm"].iter().any(|part| model.contains(part))
}

/// Whether it puts texts in the order in which they answer a question.
pub fn is_reranker(model: &str) -> bool {
    model.to_lowercase().contains("rerank")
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
        return parts.fold(format!("GPT-{version}"), |title, part| format!("{title} {}", hub_words::capital(part)));
    }
    hub_words::capital(name)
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

    let models = to_talk(&provider, offers);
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
}

/// Lets a model step in for others, in the order of the ranking.
pub fn step_in(settings: &mut AiSettings, name: String) {
    if !settings.standins.contains(&name) {
        settings.standins.push(name);
    }
}

/// The models, the best one first.
pub fn ranked(settings: &AiSettings) -> Vec<&AiModel> {
    let order = settings.ranking.as_deref().unwrap_or_default();
    let mut all: Vec<_> = settings.models.iter().collect();
    // What the hub has not ranked yet comes last.
    all.sort_by_key(|model| order.iter().position(|name| *name == model.name).unwrap_or(usize::MAX));
    all
}

/// Puts a model where another one is, and everything between them moves by one.
pub fn rank(settings: &mut AiSettings, name: &str, there: &str) {
    let mut order: Vec<String> = ranked(settings).into_iter().map(|model| model.name.clone()).collect();
    let place = |one: &str| order.iter().position(|other| other == one);
    let Some((from, to)) = place(name).zip(place(there)) else { return };
    let moved = order.remove(from);
    order.insert(to, moved);
    settings.ranking = Some(order);
}

/// Whether somebody has changed the order that the hub suggests.
pub fn is_own_order(settings: &AiSettings) -> bool {
    settings.ranking.as_ref().is_some_and(|order| *order != settings.suggested)
}

/// Takes a model out, and everything that only it needed.
pub fn remove(settings: &mut AiSettings, name: &str) {
    settings.models.retain(|model| model.name != name);
    settings.standins.retain(|standin| standin != name);
    settings.uses.retain(|_, model| model != name);
    settings.ranking.iter_mut().for_each(|order| order.retain(|model| model != name));
    if settings.small_model.as_deref() == Some(name) {
        settings.small_model = None;
    }
    let models = &settings.models;
    settings.providers.retain(|provider| models.iter().any(|model| model.provider == provider.name));
}

pub const PURPOSES: [(Purpose, &str, &str); 3] = [
    (Purpose::Standin, "Fallback", "Used when the default model isn't available"),
    (Purpose::First, "Default", "The current default becomes a fallback"),
    (Purpose::Choice, "Optional", "Anyone can choose it above the chat"),
];

/// The same for a model that somebody brings for themselves.
pub const OWN_PURPOSES: [(Purpose, &str, &str); 2] = [
    (Purpose::First, "Default", "Answers you unless you choose another model"),
    (Purpose::Choice, "Optional", "You can choose it above the chat"),
];

/// How hard a model can think, and what that means for whoever chooses it.
pub const EFFORTS: [(AiEffort, &str, &str); 4] = [
    (AiEffort::Low, "Low", "Fastest and cheapest"),
    (AiEffort::Medium, "Medium", "Good for most things"),
    (AiEffort::High, "High", "Better at hard tasks, but slower"),
    (AiEffort::Highest, "Max", "Slowest and most expensive"),
];

pub fn effort_name(effort: AiEffort) -> &'static str {
    EFFORTS.iter().find(|(one, ..)| *one == effort).map_or("", |(_, name, _)| name)
}

/// The model and how hard it thinks, such as `Claude Opus 5, High`. The usual effort goes without saying.
pub fn with_effort(name: &str, effort: AiEffort) -> String {
    match effort {
        AiEffort::Medium => name.into(),
        effort => format!("{name}, {}", effort_name(effort)),
    }
}

/// Where it runs and on whose account, such as `Runs on your hub`.
pub fn where_it_runs(choice: &AiChoice) -> String {
    match (choice.at_home, choice.own) {
        (true, false) => "Runs on your hub".into(),
        (_, true) if choice.plan => format!("Uses your {} plan", choice.provider),
        _ if choice.provider == OWN_COMPUTER => "Runs on your own computer".into(),
        (true, true) => format!("Runs on {}", choice.provider),
        (false, _) => format!("Runs at {}", choice.provider),
    }
}

/// Who gets to read `what` when the assistant does, in a sentence. `sends_to` are all that its models are from, as soon as
/// the hub has said it.
pub fn where_it_goes(what: &str, sends_to: Option<&[String]>) -> String {
    let Some(sends_to) = sends_to else { return format!("{what} is sent to the assistant's models.") };
    match and(sends_to.iter().filter(|one| *one != OWN_COMPUTER)) {
        Some(outside) => format!("{what} is sent to {outside}, where the assistant's models run."),
        None => format!("{what} stays at home, because the assistant's models run there."),
    }
}
