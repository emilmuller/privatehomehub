//! Which models the app suggests, with what providers really offer.

use hub_protocol::ai::{AiOffer, AiProtocol, AiProvider, AiSettings};
use hub_views::models::{Purpose, add, best, is_own_order, rank, ranked, remove, small, title, to_talk};

fn offers(names: &[&str]) -> Vec<AiOffer> {
    let offer = |name: &&str| AiOffer {
        model: (*name).into(),
        title: None,
        context_window: None,
        max_output: None,
        price: None,
    };
    names.iter().map(offer).collect()
}

fn provider(name: &str, protocol: AiProtocol, address: Option<&str>) -> AiProvider {
    AiProvider {
        name: name.into(),
        protocol,
        address: address.map(Into::into),
        key: None,
        has_key: false,
        account: None,
        passes_on: false,
    }
}

#[test]
fn openai_suggests_its_everyday_model() {
    let all = offers(&[
        "gpt-4o-realtime-preview",
        "gpt-5.4-mini",
        "text-embedding-3-small",
        "gpt-6-luna",
        "gpt-6.2-sol",
        "gpt-6.2-sol-2026-10-01",
        "gpt-6.3-astra",
        "whisper-1",
    ]);
    let models = to_talk(&provider("OpenAI", AiProtocol::OpenAi, None), &all);
    let names: Vec<_> = models.iter().map(title).collect();
    assert_eq!(names, ["GPT-6.3 Astra", "GPT-6.2 Sol", "GPT-6 Luna", "GPT-5.4 Mini"]);
    let chosen = &models[best(AiProtocol::OpenAi, &models)];
    assert_eq!(chosen.model, "gpt-6.2-sol");

    let mut settings = AiSettings::default();
    add(&mut settings, &provider("OpenAI", AiProtocol::OpenAi, None), &all, chosen, None, Purpose::First);
    let names: Vec<_> = settings.models.iter().map(|model| model.name.as_str()).collect();
    assert_eq!(names, ["GPT-6.2 Sol", "GPT-6 Luna"]);
    assert_eq!(settings.small_model.as_deref(), Some("GPT-6 Luna"));
    assert_eq!(settings.standins, ["GPT-6 Luna"]);

    remove(&mut settings, "GPT-6.2 Sol");
    assert_eq!(settings.providers.len(), 1);
    remove(&mut settings, "GPT-6 Luna");
    assert_eq!(settings, AiSettings::default());
}

#[test]
fn claude_suggests_opus_and_haiku_for_small_jobs() {
    let models = offers(&["claude-fable-5-2", "claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"]);
    assert_eq!(best(AiProtocol::Claude, &models), 1);
    assert_eq!(small(AiProtocol::Claude, &models), Some(3));
}

#[test]
fn two_computers_at_home_stay_apart() {
    let all = offers(&["models/Qwen3-8B-Q4_K_M.gguf", "nomic-embed-text"]);
    let models = to_talk(&provider("Ollama", AiProtocol::OpenAiChat, None), &all);
    assert_eq!(models.iter().map(title).collect::<Vec<_>>(), ["Qwen3-8B-Q4_K_M"]);
    let mut settings = AiSettings::default();
    let first = provider("Ollama", AiProtocol::OpenAiChat, Some("http://127.0.0.1:11434/v1"));
    let second = provider("Ollama", AiProtocol::OpenAiChat, Some("http://192.168.1.4:11434/v1"));
    add(&mut settings, &first, &all, &models[0], Some(32_000), Purpose::First);
    add(&mut settings, &second, &all, &models[0], Some(32_000), Purpose::First);
    let names: Vec<_> = settings.providers.iter().map(|provider| provider.name.as_str()).collect();
    assert_eq!(names, ["Ollama", "Ollama 2"]);
    assert_eq!(settings.models[0].max_output, 8000);
}

#[test]
fn another_service_steps_in() {
    let claude = offers(&["claude-opus-5-6", "claude-haiku-5-5"]);
    let mut settings = AiSettings::default();
    add(&mut settings, &provider("Claude", AiProtocol::Claude, None), &claude, &claude[0], None, Purpose::First);
    assert_eq!(settings.standins, [title(&claude[1])]);
    let other =
        provider("Gemini", AiProtocol::OpenAiChat, Some("https://generativelanguage.googleapis.com/v1beta/openai"));
    let gemini = offers(&["gemini-pro", "gemini-flash"]);
    add(&mut settings, &other, &gemini, &gemini[0], Some(256_000), Purpose::Standin);
    assert_eq!(settings.standins, [title(&claude[1]), "Gemini-pro".to_owned()]);
    assert_eq!(settings.models[0].name, title(&claude[0]));
    // Nobody but the providers themselves searches the web.
    assert!(settings.models[0].web_search && !settings.models.last().unwrap().web_search);

    // Whoever was first steps in from now on.
    add(&mut settings, &other, &gemini, &gemini[0], Some(256_000), Purpose::First);
    assert_eq!(settings.models[0].name, "Gemini-pro");
    assert_eq!(settings.standins, [title(&claude[0]), title(&claude[1])]);
    remove(&mut settings, &title(&claude[1]));
    assert_eq!(settings.standins, [title(&claude[0])]);
}

#[test]
fn people_put_the_models_in_order() {
    let all = offers(&["claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"]);
    let mut settings = AiSettings::default();
    for offer in &all {
        add(&mut settings, &provider("Claude", AiProtocol::Claude, None), &all, offer, None, Purpose::Choice);
    }
    let names: Vec<String> = all.iter().map(title).collect();
    let [opus, sonnet, haiku] = [&names[0], &names[1], &names[2]];
    (settings.ranking, settings.suggested) = (Some(names.clone()), names.clone());
    let order = |settings: &AiSettings| -> Vec<String> {
        ranked(settings).into_iter().map(|model| model.name.clone()).collect()
    };
    assert!(!is_own_order(&settings));
    rank(&mut settings, opus, haiku);
    assert_eq!(order(&settings), [sonnet.clone(), haiku.clone(), opus.clone()]);
    assert!(is_own_order(&settings));
    rank(&mut settings, opus, sonnet);
    assert_eq!(order(&settings), names);
    remove(&mut settings, sonnet);
    assert_eq!(settings.ranking, Some(vec![opus.clone(), haiku.clone()]));
}
