//! Letting a subscription pay for the AI of the person who has it, as ChatGPT wants it.

mod common;

use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Redirect, Response, sse},
    routing::{get, post},
};
use common::{TestHub, family, model::model};
use data_encoding::BASE64URL_NOPAD;
use hub_client::{
    Error, PageSignIn, Session,
    protocol::{
        accounts::{ConnectedAccount, Part, PartState, SignIn},
        ai::*,
    },
};
use serde_json::{Value, json};
use uuid::Uuid;

const EMAIL: &str = "anna@chatgpt.example";

/// What the other side knows.
#[derive(Default)]
struct Books {
    /// What each page was asked for.
    pages: Vec<HashMap<String, String>>,
    grants: Vec<String>,
    /// The keys that are still good.
    access: Vec<String>,
    refresh: String,
    has_ended: bool,
    is_used_up: bool,
    asked: Vec<Value>,
    given_back: Vec<String>,
}

type ChatGpt = Arc<Mutex<Books>>;

/// The page. Whoever opens it says yes right away. A program that it does not know gets a name.
async fn page(State(there): State<ChatGpt>, Query(asked): Query<HashMap<String, String>>) -> Redirect {
    let to = format!("{}?state={}&code=yes&client_id=app-of-anna", asked["redirect_uri"], asked["state"]);
    there.lock().unwrap().pages.push(asked);
    Redirect::to(&to)
}

async fn token(State(there): State<ChatGpt>, body: String) -> Response {
    let asked: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    let mut there = there.lock().unwrap();
    there.grants.push(asked["grant_type"].clone());
    assert_eq!((&*asked["client_id"], asked.get("client_secret")), ("app-of-anna", None));
    let is_right = match &*asked["grant_type"] {
        "authorization_code" => {
            let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, asked["code_verifier"].as_bytes());
            BASE64URL_NOPAD.encode(digest.as_ref()) == there.pages.last().unwrap()["code_challenge"]
        }
        // Each of them works once.
        _ => asked["refresh_token"] == there.refresh && !there.has_ended,
    };
    if !is_right {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response();
    }
    let number = there.grants.len();
    there.access.push(format!("key-{number}"));
    there.refresh = format!("later-{number}");
    let nonce = &there.pages.last().unwrap()["nonce"];
    let claims = json!({ "email": EMAIL, "aud": "app-of-anna", "nonce": nonce }).to_string();
    Json(json!({
        "access_token": format!("key-{number}"),
        "refresh_token": there.refresh,
        "expires_in": 3600,
        "token_type": "Bearer",
        "scope": "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct",
        "id_token": format!("e30.{}.c2lnbmVk", BASE64URL_NOPAD.encode(claims.as_bytes())),
    }))
    .into_response()
}

async fn revoke(State(there): State<ChatGpt>, body: String) {
    there.lock().unwrap().given_back.push(body);
}

fn is_let_in(there: &Books, headers: &HeaderMap) -> bool {
    let shown = headers.get(AUTHORIZATION).and_then(|key| key.to_str().ok()?.strip_prefix("Bearer "));
    shown.is_some_and(|shown| there.access.iter().any(|access| access == shown))
}

async fn models(State(there): State<ChatGpt>, headers: HeaderMap) -> Response {
    if !is_let_in(&there.lock().unwrap(), &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({ "models": [
        { "slug": "gpt-9-sol", "display_name": "GPT-9 Sol", "visibility": "list", "context_window": 300_000 },
        { "slug": "gpt-9-hidden", "display_name": "Hidden", "visibility": "hide" },
        { "slug": "gpt-9-luna", "display_name": "GPT-9 Luna", "visibility": "list" },
    ] }))
    .into_response()
}

async fn responses(State(there): State<ChatGpt>, headers: HeaderMap, Json(asked): Json<Value>) -> Response {
    let mut there = there.lock().unwrap();
    if !is_let_in(&there, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if there.is_used_up {
        let error = json!({ "error": { "code": "subscription_sharing_usage_limit_exceeded", "message": "Used up" } });
        return (StatusCode::TOO_MANY_REQUESTS, Json(error)).into_response();
    }
    there.asked.push(asked);
    let text = "From the plan";
    let item = json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": text }] });
    let events = [
        json!({ "type": "response.output_text.delta", "delta": text }),
        json!({ "type": "response.output_item.done", "item": item }),
        json!({ "type": "response.completed", "response": {
            "usage": { "input_tokens": 1000, "output_tokens": 10 },
        } }),
    ];
    let events = events.map(|event| Ok::<_, Infallible>(sse::Event::default().data(event.to_string())));
    sse::Sse::new(futures::stream::iter(events)).into_response()
}

async fn chatgpt() -> (ChatGpt, String) {
    let there = ChatGpt::default();
    let router = Router::new()
        .route("/api/accounts/authorize", get(page))
        .route("/api/accounts/oauth/token", post(token))
        .route("/api/accounts/oauth/revoke", post(revoke))
        .route("/v1/models", get(models))
        .route("/v1/responses", post(responses))
        .with_state(there.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (there, address)
}

/// What a person does: the app opens a page, and they say yes there.
async fn sign_in(session: &Session, again: Option<&ConnectedAccount>) -> Result<ConnectedAccount, Error> {
    let username = again.map(|account| account.username.clone());
    let parts = vec![Part::Models];
    let page = PageSignIn::begin(session, "chatgpt", parts, username, again.map(|account| account.id)).await?;
    let browser = reqwest::Client::builder().no_proxy().build().unwrap();
    let address = page.address().to_owned();
    let visit = tokio::spawn(async move { browser.get(address).send().await.unwrap().text().await.unwrap() });
    let answer = page.answer().await.unwrap();
    assert!(visit.await.unwrap().contains("go back to Private Home Hub"));
    let opened = session.finish_sign_in(&answer).await?;
    assert_eq!(opened.problems, []);
    Ok(opened.account)
}

async fn goes(session: &Session, account: Uuid) -> PartState {
    session.account(account).await.unwrap().used_for(Part::Models).unwrap().state.clone()
}

/// Asks something, and returns who answered.
async fn ask(session: &Session, id: Uuid) -> Made {
    let ai = session.ai();
    let before = ai.conversation(id).await.unwrap().entries.len();
    ai.say(id, "Hi").await.unwrap();
    for _ in 0..400 {
        let details = ai.conversation(id).await.unwrap();
        let is_over = details.conversation.state == ConversationState::Idle && details.queued.is_empty();
        if is_over && details.entries.len() > before + 1 {
            // The title comes after the answer.
            tokio::time::sleep(Duration::from_millis(300)).await;
            match details.entries.into_iter().last().unwrap().body {
                EntryBody::Ai { made: Some(made), .. } => return made,
                body => panic!("{body:?}"),
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no answer: {:#?}", ai.conversation(id).await.unwrap());
}

#[tokio::test]
async fn somebody_signs_in_and_their_plan_pays_only_for_them() {
    let (there, address) = chatgpt().await;
    let hub = TestHub::start_with(|config| config.sign_in_service = Some(address)).await;
    let (emil, anna) = family(&hub).await;
    model(&emil, |_| "From the home").await;
    let ai = anna.ai();

    // Nobody has to make the hub known there first.
    let services = anna.account_services_for(&[Part::Models]).await.unwrap();
    assert_eq!(services.iter().map(|service| service.id.as_str()).collect::<Vec<_>>(), ["chatgpt"]);
    assert!(matches!(services[0].sign_in, SignIn::Page { .. }) && services[0].setup.is_none());

    let signed_in = sign_in(&anna, None).await.unwrap();
    assert!(matches!(signed_in.used_for(Part::Models).unwrap().state, PartState::Current { .. }));
    let [provider] = &ai.own_settings().await.unwrap().providers[..] else { panic!("not one provider") };
    let (provider, account) = (provider.clone(), provider.account.clone().unwrap());
    assert_eq!(account.id, signed_in.id);
    assert_eq!((&*provider.name, &*account.service, &*account.username), ("ChatGPT", "chatgpt", EMAIL));
    {
        let page = there.lock().unwrap().pages[0].clone();
        assert_eq!(page["client_id"], "dynamic_agent_client");
        assert_eq!(page["resource"], "https://api.openai.com/v1");
        assert!(page["ext_agent_host_id"].starts_with("urn:uuid:") && page["redirect_uri"].ends_with("/auth/callback"));
        assert!(page["scope"].split(' ').any(|scope| scope == "chatgpt.tokens.use.direct"), "{page:?}");
    }
    let offers = ai.own_models(&provider).await.unwrap();
    assert_eq!(offers.iter().map(|offer| offer.model.as_str()).collect::<Vec<_>>(), ["gpt-9-sol", "gpt-9-luna"]);

    // She chooses one of its models.
    let mut mine = ai.own_settings().await.unwrap();
    assert_eq!(mine.providers, [provider.clone()]);
    mine.models.push(AiModel {
        name: "GPT-9 Sol".into(),
        provider: provider.name.clone(),
        model: "gpt-9-sol".into(),
        context_window: 300_000,
        max_output: 64_000,
        effort: Default::default(),
        web_search: true,
        price: None,
    });
    // The key goes nowhere else, whatever an app says.
    mine.providers[0].address = Some("https://elsewhere.example/v1".into());
    let mine = ai.change_own_settings(&mine).await.unwrap();
    assert_eq!(mine.providers, [provider.clone()]);
    ai.choose_model(Some("GPT-9 Sol".into())).await.unwrap();
    let id = ai.start(&NewConversation::default()).await.unwrap().id;
    let made = ask(&anna, id).await;
    assert!(made.by.own && made.by.plan && !made.by.at_home && made.dollars == 0., "{made:?}");
    {
        let asked = &there.lock().unwrap().asked[0];
        assert_eq!((&asked["store"], &asked["stream"]), (&json!(false), &json!(true)));
        assert!(asked.get("max_output_tokens").is_none());
    }

    // It is hers alone, and nobody can make it the home's.
    assert_eq!(emil.ai().status().await.unwrap().models.len(), 1);
    assert_eq!(emil.ai().own_settings().await.unwrap().providers, []);
    let mut homes = emil.ai().settings().await.unwrap();
    homes.providers.push(provider.clone());
    assert!(emil.ai().change_settings(&homes).await.unwrap().providers[1].account.is_none());
    let mut stolen = emil.ai().own_settings().await.unwrap();
    stolen.providers.push(provider.clone());
    assert!(emil.ai().change_own_settings(&stolen).await.is_err());

    // A key that was called back is replaced without anybody noticing.
    there.lock().unwrap().access.clear();
    assert!(ask(&anna, id).await.by.plan);
    assert_eq!(there.lock().unwrap().grants, ["authorization_code", "refresh_token"]);

    // The plan is used up, so the fallback of the home steps in.
    homes.standins = vec!["Fake".into()];
    homes.providers.truncate(1);
    emil.ai().change_settings(&homes).await.unwrap();
    there.lock().unwrap().is_used_up = true;
    let made = ask(&anna, id).await;
    assert_eq!((made.by.own, made.instead.unwrap().why), (false, Absence::PlanUsedUp));
    assert_eq!(ai.own_troubles().await.unwrap()[0].why, Absence::PlanUsedUp);
    ai.change_own_settings(&mine).await.unwrap();

    // She has thrown the hub out there. Signing in again is enough, and changes nothing else.
    {
        let mut there = there.lock().unwrap();
        (there.is_used_up, there.has_ended) = (false, true);
        there.access.clear();
    }
    assert_eq!(ask(&anna, id).await.instead.unwrap().why, Absence::SignedOut);
    there.lock().unwrap().has_ended = false;
    assert!(matches!(goes(&anna, account.id).await, PartState::SignIn { .. }));
    sign_in(&anna, Some(&signed_in)).await.unwrap();
    assert!(matches!(goes(&anna, account.id).await, PartState::Current { .. }));
    {
        let page = there.lock().unwrap().pages[1].clone();
        assert_eq!((&*page["client_id"], &*page["login_hint"]), ("app-of-anna", EMAIL));
        assert!(page.contains_key("id_token_hint"));
    }
    assert!(ask(&anna, id).await.by.plan);
    assert_eq!(ai.own_settings().await.unwrap(), mine);

    // Without the provider, there is no reason to keep the key.
    assert!(there.lock().unwrap().given_back.is_empty());
    ai.change_own_settings(&AiSettings::default()).await.unwrap();
    assert_eq!(there.lock().unwrap().given_back.len(), 1);
    assert!(!ask(&anna, id).await.by.own);
}
