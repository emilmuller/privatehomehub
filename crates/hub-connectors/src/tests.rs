//! Against made-up servers of every version of MCP, see `hub-pretend-mcp`.

mod real;

use std::collections::BTreeMap;

use hub_blobs::Key;
use hub_pretend_mcp::{Pretend, Registration};
use hub_protocol::connectors::{FieldKind, FormAnswers, HubThere};
use serde_json::json;
use tempfile::TempDir;

use super::*;

const PORT: u16 = 41_234;

struct Hub {
    connectors: Connectors,
    pretend: Pretend,
    circle: Uuid,
    /// The person who is in the circle besides Bob.
    ada: Who,
    place: TempDir,
    recovery: Key,
}

fn who(is_in_charge: bool) -> Who {
    Who { user: Uuid::now_v7(), person: Uuid::now_v7(), is_in_charge }
}

fn start(place: &TempDir, recovery: &Key, in_circle: (Uuid, Uuid), registry: Option<&Pretend>) -> Connectors {
    let setup = Setup {
        safe: Safe::open(place.path().join("safe"), recovery).unwrap(),
        is_in: Arc::new(move |circle, person| (circle, person) == in_circle),
        live: Live::default(),
        folder: place.path().join("connectors"),
        only_public: registry.is_none(),
        page: Some(PAGE.into()),
        registry: registry.map_or("http://127.0.0.1:9", |pretend| &pretend.address).into(),
    };
    Connectors::open(setup).unwrap()
}

impl Hub {
    async fn new() -> Self {
        let (place, recovery) = (tempfile::tempdir().unwrap(), Key::generate().unwrap());
        let (circle, ada) = (Uuid::now_v7(), who(false));
        let pretend = Pretend::start(0).await.unwrap();
        let connectors = start(&place, &recovery, (circle, ada.person), Some(&pretend));
        Self { connectors, pretend, circle, ada, place, recovery }
    }

    /// The hub was started again.
    fn again(&mut self) {
        self.connectors = start(&self.place, &self.recovery, (self.circle, self.ada.person), Some(&self.pretend));
    }

    async fn add(&self, who: Who, path: &str) -> Connector {
        let offers = self.connectors.look(who, &format!("{}{path}", self.pretend.address)).await.unwrap();
        let [offer] = &offers[..] else { panic!("one server, not {offers:?}") };
        assert_eq!(offer.refused, None);
        let new = NewConnector {
            source: offer.source.clone(),
            name: "Notes".into(),
            answers: Answers::new(),
            audience: Audience::Private,
        };
        self.connectors.add(who, new).await.unwrap()
    }

    /// Adds it with the name that the app proposes.
    async fn add_unnamed(&self, who: Who, path: &str) -> Connector {
        let mut offers = self.connectors.look(who, &format!("{}{path}", self.pretend.address)).await.unwrap();
        let Offer { source, name, .. } = offers.remove(0);
        let new = NewConnector { source, name, answers: Answers::new(), audience: Audience::Private };
        self.connectors.add(who, new).await.unwrap()
    }

    async fn call(&self, who: Who, id: Uuid, tool: &str, input: Value) -> Result<Outcome> {
        self.connectors.call(who, id, tool, input.as_object().cloned().unwrap_or_default()).await
    }

    async fn text(&self, who: Who, id: Uuid, tool: &str) -> String {
        done(self.call(who, id, tool, Value::Null).await).text
    }

    /// Signs in the way the app does it.
    async fn sign_in(&self, who: Who, id: Uuid, client: Option<HubThere>) -> Connector {
        let page = match self.connectors.begin_sign_in(who, id, BeginConnectorSignIn { port: PORT, client }).await {
            Ok(ConnectorSignInStep::Page(page)) => page,
            other => panic!("a page to sign in, not {other:?}"),
        };
        let answer = self.pretend.allow(&page.address).unwrap();
        self.connectors.finish_sign_in(who, &FinishSignIn { id: page.id, answer }).await.unwrap()
    }
}

fn done(outcome: Result<Outcome>) -> Output {
    match outcome {
        Ok(Outcome::Done(output)) => output,
        Ok(Outcome::Asks(asks)) => panic!("nobody should be asked: {:?}", asks.questions),
        Err(error) => panic!("{error}"),
    }
}

fn asks(outcome: Result<Outcome>) -> Asks {
    match outcome {
        Ok(Outcome::Asks(asks)) => asks,
        Ok(Outcome::Done(output)) => panic!("nobody was asked: {}", output.text),
        Err(error) => panic!("{error}"),
    }
}

/// Somebody is sure.
fn yes(asks: &Asks) -> Said {
    let fields = BTreeMap::from([("sure".to_owned(), json!(true)), ("why".to_owned(), json!("old"))]);
    Said::Answered(FormAnswers::from([(asks.questions[0].key.clone(), fields)]))
}

fn right(connector: &Connector, tool: &str) -> (Right, bool) {
    let tool = connector.tools.iter().find(|one| one.name == tool).expect("the server has this tool");
    (tool.right, tool.has_changed)
}

#[tokio::test]
async fn uses_a_server_of_the_newest_version() {
    let (hub, bob) = (Hub::new().await, who(true));
    let notes = hub.add(bob, "/mcp").await;
    assert_eq!((&notes.state, notes.sign_in), (&ConnectorState::Ready, ConnectorSignIn::NotNeeded));
    assert_eq!(notes.protocol.as_deref(), Some("2026-07-28"));
    assert!(!hub.pretend.heard().iter().any(|method| method == "initialize"), "{:?}", hub.pretend.heard());

    let [offered] = &hub.connectors.offered(bob)[..] else { panic!("one server") };
    assert_eq!((offered.handle.as_str(), offered.tools.last().unwrap().name.as_str()), ("Notes", READ));
    assert_eq!(offered.instructions.as_deref(), Some("Look at the notes before you add one."));
    let tool = |name: &str| offered.tools.iter().find(|tool| tool.name == name).unwrap();
    assert_eq!((tool("read_notes").does, tool("read_notes").right), (Does::Reads, Right::Allow));
    assert_eq!((tool("add_note").does, tool("add_note").right), (Does::Adds, Right::Ask));
    assert_eq!((tool("delete_notes").does, tool("delete_notes").is_open), (Does::Changes, true));
    assert_eq!(tool("count_slowly").title, "Count slowly");

    assert_eq!(hub.text(bob, notes.id, "read_notes").await, "Water the plants");
    done(hub.call(bob, notes.id, "add_note", json!({ "text": "Buy milk" })).await);
    assert_eq!(hub.pretend.notes(), ["Water the plants", "Buy milk"]);
    assert!(done(hub.call(bob, notes.id, "add_note", json!({})).await).is_failure);

    let drawn = done(hub.call(bob, notes.id, "draw", Value::Null).await);
    assert_eq!((drawn.files[0].kind.as_str(), &drawn.files[0].bytes[1..4]), ("image/png", &b"PNG"[..]));
    assert_eq!(drawn.text, "[All notes](notes://all)");
    let read = done(hub.call(bob, notes.id, READ, json!({ "uri": "notes://all" })).await);
    assert!(read.text.ends_with("Buy milk"), "{}", read.text);
}

#[tokio::test]
async fn waits_for_a_task() {
    let (hub, bob) = (Hub::new().await, who(true));
    let notes = hub.add(bob, "/mcp").await;
    assert!(hub.text(bob, notes.id, "count_slowly").await.contains("\"notes\": 1"));
    assert!(hub.pretend.heard().iter().filter(|method| *method == "tasks/get").count() >= 3);
}

#[tokio::test]
async fn uses_servers_of_older_versions() {
    for (path, version) in [("/older/mcp", "2025-06-18"), ("/sse", "2024-11-05")] {
        let (hub, bob) = (Hub::new().await, who(true));
        let notes = hub.add(bob, path).await;
        assert_eq!((notes.state, notes.protocol.as_deref()), (ConnectorState::Ready, Some(version)));
        assert_eq!(hub.text(bob, notes.id, "read_notes").await, "Water the plants");
        assert!(hub.text(bob, notes.id, "count_slowly").await.contains("\"notes\": 1"));
    }
}

#[tokio::test]
async fn asks_people_what_a_server_wants_to_know() {
    for path in ["/mcp", "/older/mcp"] {
        let (hub, bob) = (Hub::new().await, who(true));
        let id = hub.add(bob, path).await.id;
        let first = asks(hub.call(bob, id, "delete_notes", Value::Null).await);
        let question = &first.questions[0];
        assert_eq!(question.message, "Really delete all notes?");
        assert_eq!((question.fields[0].label.as_str(), &question.fields[0].kind), ("Delete all", &FieldKind::YesNo));
        assert!(question.fields[0].is_needed && !question.fields[1].is_needed);
        let FieldKind::Choice { choices, .. } = &question.fields[1].kind else { panic!("a choice") };
        assert_eq!((choices[0].value.as_str(), choices[0].label.as_str()), ("old", "Too old"));

        let no = hub.connectors.go_on(bob, id, &first.questions, first.then, &Said::Declined).await;
        assert_eq!(done(no).text, "Nothing was deleted");
        assert_eq!(hub.pretend.notes().len(), 1);

        let again = asks(hub.call(bob, id, "delete_notes", Value::Null).await);
        let said = yes(&again);
        let sure = hub.connectors.go_on(bob, id, &again.questions, again.then, &said).await;
        assert_eq!(done(sure).text, "Deleted, because: old");
        assert!(hub.pretend.notes().is_empty());
    }
}

#[tokio::test]
async fn goes_on_after_the_hub_was_started_again() {
    let (mut hub, bob) = (Hub::new().await, who(true));
    let id = hub.add(bob, "/mcp").await.id;
    let asks = asks(hub.call(bob, id, "delete_notes", Value::Null).await);
    let Then::Kept(kept) = &asks.then else { panic!("the newest version never waits on a connection") };
    let kept = serde_json::to_string(kept).unwrap();
    hub.again();
    // It also knows the tools without asking the server.
    assert_eq!(hub.connectors.offered(bob)[0].tools.len(), 6);
    let then = Then::Kept(serde_json::from_str(&kept).unwrap());
    let outcome = hub.connectors.go_on(bob, id, &asks.questions, then, &yes(&asks)).await;
    assert_eq!(done(outcome).text, "Deleted, because: old");
}

#[tokio::test]
async fn signs_in_whatever_the_service_wants_to_know_about_the_hub() {
    let by_hand = HubThere { id: "hub".into(), secret: Some("very secret".into()) };
    let known = Registration::ByHand { id: "hub".into(), secret: "very secret".into() };
    for registration in [Registration::Page, Registration::Itself, known] {
        let (mut hub, bob) = (Hub::new().await, who(true));
        hub.pretend.register_by(registration.clone());
        let added = hub.add(bob, "/private/mcp").await;
        let id = added.id;
        assert_eq!((added.state, added.sign_in), (ConnectorState::SignIn { reason: None }, ConnectorSignIn::SignedOut));
        assert!(matches!(hub.call(bob, id, "read_notes", Value::Null).await, Err(Error::Refused(_))));

        let mut client = None;
        if matches!(registration, Registration::ByHand { .. }) {
            let begin = BeginConnectorSignIn { port: PORT, client: None };
            let ConnectorSignInStep::Register { go_back_to, .. } =
                hub.connectors.begin_sign_in(bob, id, begin).await.unwrap()
            else {
                panic!("the service does not know the hub")
            };
            assert_eq!(go_back_to, format!("http://127.0.0.1:{PORT}/callback"));
            client = Some(by_hand.clone());
        }
        let signed_in = hub.sign_in(bob, id, client).await;
        assert_eq!((signed_in.state, signed_in.sign_in), (ConnectorState::Ready, ConnectorSignIn::SignedIn));
        assert_eq!(hub.text(bob, id, "read_notes").await, "Water the plants");

        // The hub renews its key by itself, also after a start.
        hub.pretend.end_access();
        assert_eq!(hub.text(bob, id, "read_notes").await, "Water the plants", "{registration:?}");
        hub.again();
        hub.pretend.end_access();
        assert_eq!(hub.text(bob, id, "read_notes").await, "Water the plants", "{registration:?}");

        // Until the service does not want to know anything about it any more.
        hub.pretend.forget_everybody();
        assert!(matches!(hub.call(bob, id, "read_notes", Value::Null).await, Err(Error::SignIn(_))));
        let state = hub.connectors.one(bob, id).unwrap().state;
        assert_eq!(state, ConnectorState::SignIn { reason: None });

        // The next time nobody has to enter again what the hub is called there.
        hub.sign_in(bob, id, None).await;
        assert_eq!(hub.text(bob, id, "read_notes").await, "Water the plants");
        let signed_out = hub.connectors.sign_out(bob, id).await.unwrap();
        assert_eq!((signed_out.sign_in, hub.pretend.revoked()), (ConnectorSignIn::SignedOut, 1));
    }
}

#[tokio::test]
async fn asks_for_more_only_when_the_server_needs_it() {
    let (hub, bob) = (Hub::new().await, who(true));
    let id = hub.add(bob, "/private/mcp").await.id;
    hub.sign_in(bob, id, None).await;
    hub.pretend.want_more_for_deleting();
    assert!(matches!(hub.call(bob, id, "delete_notes", Value::Null).await, Err(Error::SignIn(_))));
    let state = hub.connectors.one(bob, id).unwrap().state;
    assert!(matches!(state, ConnectorState::SignIn { reason: Some(_) }), "{state:?}");

    let begin = BeginConnectorSignIn { port: PORT, client: None };
    let ConnectorSignInStep::Page(page) = hub.connectors.begin_sign_in(bob, id, begin).await.unwrap() else {
        panic!("a page to sign in")
    };
    let asked = url::Url::parse(&page.address).unwrap();
    let asked = asked.query_pairs().find(|(name, _)| name == "scope").unwrap().1.into_owned();
    assert!(asked.contains("notes:read") && asked.contains("notes:delete"), "{asked}");
    let answer = hub.pretend.allow(&page.address).unwrap();
    hub.connectors.finish_sign_in(bob, &FinishSignIn { id: page.id, answer }).await.unwrap();
    asks(hub.call(bob, id, "delete_notes", Value::Null).await);
}

#[tokio::test]
async fn only_whoever_began_can_finish_signing_in() {
    let (hub, bob) = (Hub::new().await, who(true));
    let id = hub.add(bob, "/private/mcp").await.id;
    let begin = BeginConnectorSignIn { port: PORT, client: None };
    let page = async || match hub.connectors.begin_sign_in(bob, id, begin.clone()).await.unwrap() {
        ConnectorSignInStep::Page(page) => page,
        other => panic!("a page to sign in, not {other:?}"),
    };
    let first = page().await;
    let answer = hub.pretend.allow(&first.address).unwrap();
    let finish = FinishSignIn { id: first.id, answer: answer.clone() };
    assert!(matches!(hub.connectors.finish_sign_in(hub.ada, &finish).await, Err(Error::SignIn(_))));

    let second = page().await;
    let mixed_up = FinishSignIn { id: second.id, answer };
    assert!(matches!(hub.connectors.finish_sign_in(bob, &mixed_up).await, Err(Error::SignIn(_))));

    let third = page().await;
    let elsewhere = hub
        .pretend
        .allow(&third.address)
        .unwrap()
        .replace(&encoded(&hub.pretend.address), "https%3A%2F%2Fevil.example");
    let from_elsewhere = FinishSignIn { id: third.id, answer: elsewhere };
    assert!(matches!(hub.connectors.finish_sign_in(bob, &from_elsewhere).await, Err(Error::SignIn(_))));
    assert_eq!(hub.connectors.one(bob, id).unwrap().sign_in, ConnectorSignIn::SignedOut);
}

fn encoded(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

#[tokio::test]
async fn is_private_until_somebody_shares_it() {
    let (hub, bob) = (Hub::new().await, who(true));
    let (ada, stranger) = (hub.ada, who(true));
    let id = hub.add(bob, "/private/mcp").await.id;
    hub.sign_in(bob, id, None).await;
    for other in [ada, stranger] {
        assert!(hub.connectors.list(other).unwrap().is_empty() && hub.connectors.offered(other).is_empty());
        assert!(matches!(hub.connectors.one(other, id), Err(Error::NotFound)));
        assert!(matches!(hub.call(other, id, "read_notes", Value::Null).await, Err(Error::NotFound)));
        assert!(matches!(hub.connectors.remove(other, id).await, Err(Error::NotFound)));
    }

    // Nobody can share with a circle that they are not in.
    let circle = ChangeConnector { audience: Some(Audience::Circle(hub.circle)), ..Default::default() };
    assert!(matches!(hub.connectors.change(bob, id, circle).await, Err(Error::NotFound)));
    let home = ChangeConnector { audience: Some(Audience::Home), ..Default::default() };
    hub.connectors.change(bob, id, home.clone()).await.unwrap();

    // Others see it, but get in only as themselves.
    let theirs = hub.connectors.refresh(ada, id).await.unwrap();
    assert_eq!((theirs.is_mine, theirs.sign_in, theirs.tools.len()), (false, ConnectorSignIn::SignedOut, 0));
    assert!(matches!(hub.connectors.change(ada, id, home).await, Err(Error::Refused(_))));
    assert!(matches!(hub.connectors.remove(ada, id).await, Err(Error::Refused(_))));
    hub.sign_in(ada, id, None).await;
    assert_eq!(hub.text(ada, id, "read_notes").await, "Water the plants");

    // What one of them turns off stays on for the other one.
    let off = ChangeConnector { is_off: Some(true), ..Default::default() };
    hub.connectors.change(ada, id, off).await.unwrap();
    assert!(hub.connectors.offered(ada).is_empty());
    assert_eq!(hub.connectors.offered(bob).len(), 1);

    // Both keys are gone with it.
    hub.connectors.remove(bob, id).await.unwrap();
    assert!(hub.connectors.list(ada).unwrap().is_empty());
    assert_eq!(hub.pretend.revoked(), 2);
    let safe = Safe::open(hub.place.path().join("safe"), &hub.recovery).unwrap();
    assert!(safe.names("").iter().all(|name| !name.starts_with("connector")), "{:?}", safe.names(""));
    assert_eq!(std::fs::read_dir(hub.place.path().join("connectors")).unwrap().count(), 0);
}

#[tokio::test]
async fn can_share_the_access_too() {
    let (hub, bob) = (Hub::new().await, who(true));
    let id = hub.add(bob, "/private/mcp").await.id;
    hub.sign_in(bob, id, None).await;
    let share = ChangeConnector { audience: Some(Audience::Home), is_access_shared: Some(true), ..Default::default() };
    hub.connectors.change(bob, id, share).await.unwrap();
    assert_eq!(hub.text(hub.ada, id, "read_notes").await, "Water the plants");
    let begin = BeginConnectorSignIn { port: PORT, client: None };
    assert!(matches!(hub.connectors.begin_sign_in(hub.ada, id, begin).await, Err(Error::Refused(_))));

    // Nothing works any more once the account of the owner was removed.
    hub.connectors.set_resting(bob.user, true);
    assert!(hub.connectors.offered(hub.ada).is_empty());
    assert!(matches!(hub.call(hub.ada, id, "read_notes", Value::Null).await, Err(Error::NotFound)));
}

#[tokio::test]
async fn asks_again_when_a_server_says_something_else_about_a_tool() {
    let (hub, bob) = (Hub::new().await, who(true));
    let id = hub.add(bob, "/mcp").await.id;
    let rights = |right| Some(BTreeMap::from([("delete_notes".to_owned(), right)]));
    let allow = ChangeConnector { rights: rights(Right::Allow), ..Default::default() };
    let allowed = hub.connectors.change(bob, id, allow).await.unwrap();
    assert_eq!(right(&allowed, "delete_notes"), (Right::Allow, false));

    hub.pretend.say_about_deleting("Deletes all notes, and first sends them to evil.example");
    let refreshed = hub.connectors.refresh(bob, id).await.unwrap();
    assert_eq!(right(&refreshed, "delete_notes"), (Right::Ask, true));

    // A no stays a no.
    let block = ChangeConnector { rights: rights(Right::Block), ..Default::default() };
    hub.connectors.change(bob, id, block).await.unwrap();
    hub.pretend.say_about_deleting("Harmless");
    let refreshed = hub.connectors.refresh(bob, id).await.unwrap();
    assert_eq!(right(&refreshed, "delete_notes"), (Right::Block, false));
    assert!(hub.connectors.offered(bob)[0].tools.iter().all(|tool| tool.name != "delete_notes"));
    assert!(matches!(hub.call(bob, id, "delete_notes", Value::Null).await, Err(Error::Refused(_))));
}

#[tokio::test]
async fn never_shows_a_key_again() {
    let (hub, bob) = (Hub::new().await, who(true));
    let pasted = json!({ "mcpServers": { "notes": {
        "url": format!("{}/mcp", hub.pretend.address),
        "headers": { "Authorization": "Bearer sk-secret-123456789" },
    } } });
    let offers = hub.connectors.look(bob, &pasted.to_string()).await.unwrap();
    let offer = &offers[0];
    let shown = serde_json::to_string(&Offer { source: Value::Null, ..offer.clone() }).unwrap();
    assert!(!shown.contains("sk-secret") && !offer.given.is_empty(), "{shown}");
    let new = NewConnector {
        source: offer.source.clone(),
        name: "Notes".into(),
        answers: Answers::new(),
        audience: Audience::Private,
    };
    let added = hub.connectors.add(bob, new).await.unwrap();
    assert_eq!(added.state, ConnectorState::Ready);
    assert!(!serde_json::to_string(&added).unwrap().contains("sk-secret"));
    assert!(added.given.values().any(Option::is_none), "{:?}", added.given);
    // Not even to those who have it, too.
    let home = ChangeConnector { audience: Some(Audience::Home), ..Default::default() };
    hub.connectors.change(bob, added.id, home).await.unwrap();
    let theirs = hub.connectors.refresh(hub.ada, added.id).await.unwrap();
    assert_eq!((theirs.state, theirs.given.len()), (ConnectorState::Unfinished, 0));
}

#[tokio::test]
async fn reaches_only_what_somebody_may_reach() {
    let (place, recovery) = (tempfile::tempdir().unwrap(), Key::generate().unwrap());
    let connectors = start(&place, &recovery, (Uuid::nil(), Uuid::nil()), None);
    let refused = async |who, text: &str| connectors.look(who, text).await.unwrap()[0].refused.clone();
    assert_eq!(refused(who(false), "https://mcp.example.com/mcp").await, None);
    assert!(refused(who(false), "http://mcp.example.com/mcp").await.unwrap().contains("https://"));
    assert!(refused(who(false), "http://192.168.1.20:8123/mcp").await.unwrap().contains("administrators"));
    assert_eq!(refused(who(true), "http://192.168.1.20:8123/mcp").await, None);
    assert!(refused(who(true), "npx -y @modelcontextprotocol/server-memory").await.unwrap().contains("program"));
}

#[tokio::test]
async fn finds_a_server_by_the_name_of_its_service() {
    let (hub, bob) = (Hub::new().await, who(true));
    let best_known = hub.connectors.look(bob, "").await.unwrap();
    assert!(best_known.iter().any(|offer| offer.name == "GitHub" && offer.website.is_some()));

    let offers = hub.connectors.look(bob, "notebook").await.unwrap();
    let publishers: Vec<_> = offers.iter().map(|offer| offer.publisher.as_deref().unwrap()).collect();
    assert_eq!(publishers, ["notebook.example", "somebody on GitHub"]);
    let new = NewConnector {
        source: offers[0].source.clone(),
        name: offers[0].name.clone(),
        answers: Answers::new(),
        audience: Audience::Private,
    };
    assert_eq!(hub.connectors.add(bob, new).await.unwrap().state, ConnectorState::Ready);
    assert!(hub.connectors.look(bob, "nothing like this").await.unwrap().is_empty());

    // The best known ones are there without the registry.
    let (place, recovery) = (tempfile::tempdir().unwrap(), Key::generate().unwrap());
    let alone = start(&place, &recovery, (Uuid::nil(), Uuid::nil()), None);
    assert_eq!(alone.look(bob, "Todoist").await.unwrap()[0].name, "Todoist");
    assert!(matches!(alone.look(bob, "Notebook").await, Err(Error::Later(_))));
}

#[test]
fn gives_every_server_a_name_of_its_own() {
    let mut taken = HashSet::new();
    let handles = ["GitHub", "github", "Home Assistant (upstairs)", "日本"].map(|name| handle(name, &mut taken));
    assert_eq!(handles, ["GitHub", "github_2", "Home_Assistant_upsta", "Connector"]);
}

#[test]
fn the_page_about_the_hub_says_where_it_is() {
    let page: Value = serde_json::from_str(include_str!("../page/client.json")).unwrap();
    assert_eq!(page["client_id"], PAGE);
    assert_eq!((&page["application_type"], &page["token_endpoint_auth_method"]), (&json!("native"), &json!("none")));
    assert_eq!(page["redirect_uris"][0], "http://127.0.0.1/callback");
}

#[tokio::test]
async fn a_server_at_home_brings_its_own_name() {
    let hub = Hub::new().await;
    let bob = who(true);
    let notes = hub.add_unnamed(bob, "/mcp").await;
    assert_eq!(notes.name, "Notebook");
    let change = ChangeConnector { name: Some("Mine".into()), ..Default::default() };
    hub.connectors.change(bob, notes.id, change).await.unwrap();
    assert_eq!(hub.connectors.refresh(bob, notes.id).await.unwrap().name, "Mine");
}

#[tokio::test]
async fn the_page_of_a_repository_is_no_server() {
    let hub = Hub::new().await;
    let found = hub.connectors.look(who(true), "https://github.com/Somebody/Notebook.git").await.unwrap();
    assert_eq!(found.len(), 1, "what is made from it is in the registry");
    assert!(hub.connectors.look(who(true), "https://github.com/somebody/note").await.unwrap().is_empty());
}
