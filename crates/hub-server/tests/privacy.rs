//! Nobody gets at what is private to somebody else, whichever way they try. This runs before every release.
//!
//! Two adults and a child live here, and one of the adults runs the hub. Each of them keeps something of every kind, and
//! the adults share some things that the child is not in on. All of that contains a word that is nowhere else. Then
//! everybody goes through every address that the hub has, with the ids of what the others keep, and must neither meet
//! one of their words nor change anything of theirs. The addresses come from the code of the hub, so a new one is tried
//! without anybody thinking of it.

mod common;

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};

use axum::extract::Request;
use common::{
    TestHub, finished, form,
    friends::{Friends, friends, until, upload},
    model::model,
    owner,
    people::Person,
    ways::{Way, ways, ways_for_homes},
};
use futures::StreamExt;
use hub_client::{
    Error, Hub as FoundHub, SentFile, Session,
    messenger::ChatKind,
    protocol::{
        Audience, Folder, HubLink, NewBackup, PlaceConfig,
        accounts::NewAccount,
        apps::{Access, Allowed},
        children::{ChildArea, ChildRule},
        tables::MOST_TABLE_ROWS,
    },
};
use hub_pretend_mail::{PretendMail, Skills};
use hub_server::Hub;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use parking_lot::Mutex;
use reqwest::{Method, RequestBuilder};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// Whoever lives here.
struct Somebody {
    name: &'static str,
    session: Session,
    /// The words that only they may meet, in what they keep for themselves and for a group they are in.
    words: Vec<&'static str>,
    /// Everything they may ask the hub about, as the hub calls it.
    audiences: Vec<String>,
}

/// What the hub answers: what came back, or how it refuses.
type Answer = Result<Vec<u8>, String>;

impl Somebody {
    /// What the hub answers. If it has too much to do on a slow computer, it says that something went wrong, so that only
    /// counts if it says so again and again.
    async fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Answer {
        for _ in 0..2 {
            match self.ask_once(method, path, body).await {
                Err(problem) if problem.starts_with("Internal") => tokio::time::sleep(Duration::from_secs(5)).await,
                answer => return answer,
            }
        }
        self.ask_once(method, path, body).await
    }

    async fn ask_once(&self, method: &str, path: &str, body: Option<&Value>) -> Answer {
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let build = |request: RequestBuilder| match body {
            Some(body) => request.json(body),
            None => request,
        };
        let asked = tokio::time::timeout(Duration::from_secs(60), async {
            let answer = self.session.send(method, path, build).await?;
            let kind = answer.headers().get("content-type").and_then(|kind| kind.to_str().ok()).unwrap_or_default();
            // Those go on for as long as somebody listens.
            if kind.starts_with("text/event-stream") {
                return Ok(b"news from now on".to_vec());
            }
            Ok(answer.bytes().await?.to_vec())
        });
        match asked.await {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(Error::Refused(problem))) => Err(format!("{:?}: {}", problem.code, problem.title)),
            Ok(Err(other)) => Err(format!("{other:?}")),
            Err(_) => panic!("{} waits forever for {path}", self.name),
        }
    }

    /// Does something that has to work.
    async fn does(&self, method: &str, path: &str, body: Value) -> Value {
        let answer = self.ask(method, path, Some(&body)).await;
        let answer = answer.unwrap_or_else(|error| panic!("{} cannot {method} {path} {body}: {error}", self.name));
        serde_json::from_slice(&answer).unwrap_or_default()
    }
}

fn id(answer: &Value) -> String {
    answer["id"].as_str().unwrap_or_else(|| panic!("no id in {answer}")).to_owned()
}

fn photo(seed: u8) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(320, 240, |x, y| {
        image::Rgb([x as u8 ^ seed, y as u8, seed.wrapping_mul(37).wrapping_add((x * y) as u8)])
    });
    let mut jpeg = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

const ZONE: &str = "Europe/Oslo";

/// What other homes can be let into, by its area in `/shares`.
struct Shareable {
    calendar: String,
    album: String,
    folder: String,
}

impl Shareable {
    fn all(&self) -> [(&str, &str); 3] {
        [("calendars", &self.calendar), ("photos", &self.album), ("files", &self.folder)]
    }
}

/// Somebody keeps one of everything that can be for `of`, each with `word` in it.
async fn keeps(who: &Somebody, of: &str, word: &str, child: &str) -> Shareable {
    let today = Timestamp::now().to_zoned_datetime(TimeZone::get(ZONE).unwrap());
    let soon = |hours: i64| (&today + hours.hours()).strftime("%Y-%m-%dT%H:%M:%S").to_string();
    let calendar = json!({ "audience": of, "name": format!("Calendar {word}"), "color": "#3F7AE0" });
    let calendar = id(&who.does("POST", "/calendars", calendar).await);
    let event = json!({
        "calendar": calendar, "title": format!("Appointment {word}"), "location": format!("Street {word}"),
        "notes": format!("Bring {word}"), "reminders": [10], "people": [{ "person": child }],
        "when": { "type": "times", "start": soon(1), "end": soon(2), "time_zone": ZONE },
    });
    let event = id(&who.does("POST", &format!("/calendar/events?time_zone={ZONE}"), event).await);
    let (person, organization) = (Uuid::now_v7(), Uuid::now_v7());
    let contact = json!({
        "id": person, "audience": of, "name": format!("Contact {word}"), "about": format!("Knows {word}"),
        "phones": [{ "value": format!("+47 {word}") }],
        "emails": [{ "value": format!("{word}@people.example") }], "addresses": [], "links": [],
    });
    who.does("PUT", &format!("/contacts/{person}"), contact).await;
    let clinic = json!({
        "id": organization, "is": "organization", "audience": of, "name": format!("Clinic {word}"),
        "hours": format!("Monday {word}"), "phones": [], "emails": [], "addresses": [], "links": [],
    });
    who.does("PUT", &format!("/contacts/{organization}"), clinic).await;
    let belongs = format!("/contacts/{organization}/people/{person}");
    who.does("PUT", &belongs, json!({ "role": format!("Doctor {word}") })).await;
    let field = json!({ "of": of, "title": format!("Field {word}"), "is": format!("It is {word}") });
    who.does("PUT", &format!("/things/{child}/fields"), field).await;
    let place = json!({
        "audience": of, "name": format!("Place {word}"), "address": format!("Road {word}"),
        "latitude": 59.9, "longitude": 10.7,
    });
    who.does("POST", "/places", place).await;

    let space: Audience = of.parse().unwrap();
    let folder = json!({ "space": of, "parent": null, "name": format!("Folder {word}") });
    let folder = id(&who.does("POST", "/folders", folder).await);
    let inside = upload(&who.session, space, &format!("Inside {word}.txt"), format!("In it: {word}").as_bytes()).await;
    let there = json!({ "move_to": { "space": of, "parent": folder } });
    who.does("PATCH", &format!("/files/{}", inside.id), there).await;
    let attached = json!({ "add": [
        { "type": "thing", "source": "files", "id": inside.id },
        { "type": "web", "address": format!("https://{word}.example/"), "title": format!("Website {word}") },
    ] });
    who.does("POST", &format!("/attachments/home/{event}"), attached).await;
    let diary = format!("The diary says {word}.");
    let diary = upload(&who.session, space, &format!("Diary {word}.txt"), diary.as_bytes()).await;
    let seed = word.bytes().fold(7, |sum: u8, letter| sum.wrapping_mul(31).wrapping_add(letter));
    let beach = upload(&who.session, space, &format!("Photo {word}.jpg"), &photo(seed)).await;
    let gone = upload(&who.session, space, &format!("Deleted {word}.txt"), format!("Once {word}").as_bytes()).await;
    who.ask("DELETE", &format!("/files/{}", gone.id), None).await.unwrap();
    let album = id(&who.does("POST", "/albums", json!({ "space": of, "name": format!("Album {word}") })).await);
    who.does("PUT", &format!("/albums/{album}/files/{}", beach.id), json!({})).await;
    who.does("POST", &format!("/files/{}/tags", beach.id), json!({ "who": { "person": child } })).await;

    who.does("POST", "/wiki/memos", json!({ "of": of, "text": format!("Remember {word}") })).await;
    let page = json!({
        "of": of, "id": null, "folder": format!("Shelf {word}"), "name": format!("Page {word}"),
        "about": format!("All about {word}"), "always": true, "private": false, "text": format!("It says {word}."),
    });
    who.does("POST", "/wiki/pages", page).await;
    who.does("POST", "/papers", json!({ "files": [diary.id] })).await;
    // There are no posts for oneself.
    if space != Audience::Private {
        let post = json!({ "audience": of, "text": format!("Post {word}"), "photos": [beach.id], "homes": [] });
        let post = id(&who.does("POST", "/posts", post).await);
        who.does("POST", &format!("/posts/{post}/comments"), json!({ "text": format!("Comment {word}") })).await;
    }
    let source = json!({ "thing": { "kind": "file", "id": diary.id }, "title": diary.name, "audience": of });
    let task = json!({ "name": format!("Do {word}"), "notes": format!("Because of {word}"), "source": source });
    who.does("POST", "/to-dos", task).await;
    let project = json!({ "name": format!("Project {word}"), "about": format!("Plans for {word}"), "audience": of });
    let project = id(&who.does("POST", "/ai/projects", project).await);
    who.does("POST", &format!("/ai/projects/{project}/things"), json!({ "things": [diary.id] })).await;
    let missing = json!({
        "audience": of, "title": format!("Missing {word}"), "missing": format!("There is no {word}"),
        "idea": format!("Add {word}"),
    });
    who.does("POST", "/features", missing).await;
    // Nothing answers there, and it is a connector all the same.
    let server = json!({ "text": format!("https://{word}.example/mcp") });
    let mut offers = who.does("POST", "/connectors/look", server).await;
    let connector =
        json!({ "source": offers[0]["source"].take(), "name": format!("Connector {word}"), "audience": of });
    who.does("POST", "/connectors", connector).await;
    let automation = json!({
        "audience": of, "name": format!("Automation {word}"), "about": format!("Runs for {word}"),
        "code": format!("import {{ observable }} from \"home\";\nexport const wish = observable(\"{word}\");"),
        "why": format!("Because of {word}"),
    });
    who.does("POST", "/house/automations", automation).await;
    Shareable { calendar, album, folder }
}

/// What nobody can share with a group from the start, such as their mail.
async fn keeps_for_themselves(who: &Somebody, word: &str, mail: &PretendMail) {
    // Nobody else gets to know that they have this mailbox.
    let address = format!("{word}@post.example");
    mail.add_mailbox(&address, "abcd efgh");
    let sent = Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000");
    mail.deliver(
        &address,
        &format!(
            "From: Someone <{word}@friends.example>\nTo: {address}\nSubject: Letter {word}\nMessage-ID: \
             <{word}@friends.example>\nDate: {sent}\nMIME-Version: 1.0\nContent-Type: multipart/mixed; \
             boundary=\"b\"\n\n--b\nContent-Type: text/html\n\n<p>Dear friend, <b>{word}</b>.</p>\n--b\n\
             Content-Type: text/plain; name=\"note-{word}.txt\"\nContent-Disposition: attachment; \
             filename=\"note-{word}.txt\"\n\nAttached {word}\n--b--\n"
        ),
    );
    who.session.add_mailbox(&NewAccount::mailbox(&address, "abcd efgh")).await.unwrap();
    until("the mail", || async {
        let found = who.does("POST", "/mail/threads/find", json!({})).await;
        found["threads"].as_array().filter(|threads| !threads.is_empty()).map(drop)
    })
    .await;
    let mut draft = who.does("POST", "/mail/drafts", json!({})).await;
    let path = format!("/mail/drafts/{}", id(&draft));
    draft["content"]["subject"] = format!("Draft {word}").into();
    draft["content"]["text"] = format!("I want to say {word}").into();
    who.does("PUT", &path, draft["content"].take()).await;
    let label = id(&who.does("POST", "/mail/labels", json!({ "name": format!("Label {word}") })).await);
    let template = json!({ "name": format!("Template {word}"), "subject": word, "text": format!("Always {word}") });
    who.does("POST", "/mail/templates", template).await;
    let rule = json!({ "fits": { "words": [word] }, "changes": [{ "do": "label", "to": { "label": label, "on": true } }], "is_on": true });
    who.does("POST", "/mail/rules", json!({ "details": rule })).await;

    let chat = id(&who.does("POST", "/ai/conversations", json!({ "title": format!("Chat {word}") })).await);
    let words = json!({ "content": [{ "type": "text", "text": format!("Nobody may know about {word}") }] });
    who.does("POST", &format!("/ai/conversations/{chat}/messages"), words).await;
    who.does("POST", "/ai/schedules", json!({ "words": format!("Every Monday, think of {word}"), "time_zone": ZONE }))
        .await;
    let app = json!({ "name": format!("App {word}"), "allowed": { "areas": { "files": "read" }, "private": true } });
    who.does("POST", "/apps", app).await;
    let page = json!({ "pages": { "calendar": { "name": format!("My {word}") } } });
    who.does("POST", "/customizations", page).await;
}

/// A model that does what somebody writes, such as `call write_page {…}`.
fn obeys(last: &str) -> &'static str {
    let last: Value = serde_json::from_str(last).unwrap_or_default();
    let parts = last.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str());
    let call = parts.chain(last.as_str()).flat_map(str::lines).find(|line| line.starts_with("call "));
    call.map_or("Done.", |call| call.to_owned().leak())
}

/// Their assistant makes something of its own for them: data, a page that shows it, and a skill.
async fn has_things_made(hub: &TestHub, who: &Somebody, word: &str) {
    let app = TheirApp::new(hub, who).await;
    let table = format!("list_{word}");
    let made = json!({
        "database": "private", "summary": format!("A list about {word}"),
        "statements": [
            format!("create table {table} (id serial primary key, what text not null)"),
            format!("comment on table {table} is 'What {word} needs'"),
            format!("insert into {table} (what) values ('Buy {word}')"),
        ],
    });
    let code = format!(
        "function view() {{ const all = sql`select what from {table}`; \
         return [html`<p>${{all.map(one => one.what).join(', ')}}</p>`]; }}"
    );
    let page = json!({ "name": format!("Screen {word}"), "place": "private", "icon": "book", "about": "A list", "code": code, "why": format!("For {word}") });
    let skill = json!({
        "name": format!("Skill {word}"), "folder": "Skills", "about": { "text": format!("How to do {word}") },
        "how_to": format!("Do {word} twice."), "why": "It helps",
    });
    let answer = app.tool("change_data", made).await;
    assert!(!answer.contains(r#""isError":true"#), "{answer}");
    for (tool, input, all) in [("save_screen", page, "/screens"), ("write_page", skill, "/wiki")] {
        let name = input["name"].as_str().unwrap().to_lowercase();
        let chat = id(&who.does("POST", "/ai/conversations", json!({ "title": format!("Make {word}") })).await);
        let words = json!({ "content": [{ "type": "text", "text": format!("call {tool} {input}") }] });
        who.does("POST", &format!("/ai/conversations/{chat}/messages"), words).await;
        let look = async |path: &str| String::from_utf8_lossy(&who.ask("GET", path, None).await.unwrap()).into_owned();
        for wait in 0.. {
            if says(&look(all).await, &name) {
                break;
            }
            assert!(wait < 200, "{tool} made nothing: {}", look(&format!("/ai/conversations/{chat}")).await);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// Everybody at home sees this task, and nobody else that it comes from an email, or from whom.
async fn hands_out_a_task(who: &Somebody, word: &str) {
    let lists: Vec<Value> = serde_json::from_slice(&who.ask("GET", "/to-dos/lists", None).await.unwrap()).unwrap();
    let list = lists.iter().find(|list| list["audience"] == "home").map(id).expect("a list for the family");
    let source = json!({ "thing": { "kind": "mail", "id": Uuid::now_v7() }, "title": word, "audience": "private" });
    who.does("POST", "/to-dos", json!({ "name": "Water the plants", "list": list, "source": source })).await;
}

/// Everybody at home sees this event, and nobody else that a file of one's own is attached to it.
async fn attaches_to_what_everybody_sees(who: &Somebody, word: &str) {
    let ticket = upload(&who.session, Audience::Private, &format!("Ticket {word}.txt"), word.as_bytes()).await;
    let calendars: Vec<Value> = serde_json::from_slice(&who.ask("GET", "/calendars", None).await.unwrap()).unwrap();
    let is_it = |one: &&Value| one["audience"] == "home" && one["content"]["type"] == "events";
    let calendar = calendars.iter().find(is_it).map(id).expect("a calendar for the family");
    let event = json!({
        "calendar": calendar, "title": "Holiday", "when": { "type": "days", "first": today(), "last": today() },
        "attachments": [{ "type": "thing", "source": "files", "id": ticket.id }],
    });
    who.does("POST", &format!("/calendar/events?time_zone={ZONE}"), event).await;
}

/// Emil and Anna talk where Leo is not: in a chat with only the two of them, and in one that the assistant is in as well.
/// Leo talks with Emil.
struct Talks {
    emil: Person,
    anna: Person,
    leo: Person,
    /// The chats that Leo is not in, what they are about, and a file in each of them.
    without_leo: [(Uuid, &'static str, SentFile); 2],
}

impl Talks {
    async fn begin([emil, anna, leo]: &[Somebody; 3], folder: &Path) -> Self {
        let emil = Person::open(&emil.session, folder).await;
        let anna = Person::open(&anna.session, folder).await;
        let leo = Person::open(&leo.session, folder).await;
        emil.can_reach(&[anna.address, leo.address]).await;
        emil.sees("the assistant", |view| {
            view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
        })
        .await;
        let theirs = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
        let assisted = emil.chats.start(ChatKind::Group, "Surprise", "", &[anna.address], true).unwrap();
        let with_leo = emil.chats.start(ChatKind::Direct, "", "", &[leo.address], false).unwrap();
        emil.chats.say(with_leo, "Hello").unwrap();
        leo.reads(with_leo, "Hello").await;
        leo.session.send_chat_bytes(with_leo, "a dinosaur".into()).await.unwrap();
        let mut without_leo = Vec::new();
        for (chat, word) in [(theirs, SAID), (assisted, SHARED)] {
            emil.chats.say(chat, format!("About {word}").as_str()).unwrap();
            anna.reads(chat, &format!("About {word}")).await;
            let file = emil.session.send_chat_bytes(chat, format!("A file about {word}").into()).await.unwrap();
            without_leo.push((chat, word, file));
        }
        Self { emil, anna, leo, without_leo: without_leo.try_into().ok().unwrap() }
    }

    /// What Emil and Anna wrote is still there for both of them, and Leo gets nothing even with the key.
    async fn are_as_before(&self) {
        for (chat, word, file) in &self.without_leo {
            for who in [&self.emil, &self.anna] {
                who.reads(*chat, &format!("About {word}")).await;
                let content = who.session.chat_file(*chat, file).await.unwrap();
                assert_eq!(content, format!("A file about {word}").into_bytes());
            }
            self.leo.session.chat_file(*chat, file).await.unwrap_err();
            assert!(self.leo.chats.view().borrow().chat(*chat).is_none());
        }
    }
}

/// One day for the whole run: what is asked is compared with what was asked before, also when it is midnight in between.
fn today() -> Date {
    static TODAY: OnceLock<Date> = OnceLock::new();
    *TODAY.get_or_init(|| Timestamp::now().to_zoned_datetime(TimeZone::get(ZONE).unwrap()).date())
}

/// What a request asks for besides the path. One address takes what it knows of these and ignores the rest.
fn queries(who: &Somebody, child: &str) -> Vec<String> {
    let today = today();
    let all = |space: &str, word: &str| {
        format!(
            "space={space}&of={space}&time_zone={ZONE}&today={today}&person={child}&text={word}&q={word}&words={word}\
             &search={word}&south=-90&north=90&west=-180&east=180&latitude=59.9&longitude=10.7&is_check=true&applies_to=everything&address={word}@friends.example&apart=1&beginning={word}\
             &name=list_{word}&key=%5B%221%22%5D"
        )
    };
    let words = who.words.iter().copied().chain(["a"]);
    who.audiences.iter().zip(words.cycle()).map(|(space, word)| all(space, word)).collect()
}

/// What somebody gets to see when they look at everything they can find an address for.
#[derive(Default)]
struct Seen {
    /// By address, such as `/files/01a…/details`.
    answers: BTreeMap<String, Vec<u8>>,
    /// The ids in each area, such as `files`.
    ids: BTreeMap<String, BTreeSet<String>>,
    /// The ids that the hub names when it is asked about another one.
    goes: BTreeMap<String, BTreeSet<String>>,
}

/// What people ask for without changing anything, although it looks as if they did.
fn questions(who: &Somebody) -> Vec<(&'static str, Value)> {
    let (from, to) = (today() - 1.month(), today() + 1.year());
    let mut all = vec![
        ("/mail/threads/find", json!({})),
        ("/calendar/agenda", json!({ "from": from, "to": to, "time_zone": ZONE })),
        ("/search", json!({ "text": "", "most": 100 })),
    ];
    for word in who.words.iter().copied().chain(["diary", "letter", "appointment"]) {
        all.push(("/search", json!({ "text": word, "most": 100, "is_long": true })));
        all.push(("/mail/threads/find", json!({ "words": word })));
    }
    all
}

/// How often the same person asks at the same time.
const AT_ONCE: usize = 24;

/// These go on for as long as somebody listens, look at the whole world, or ask somebody outside.
fn is_worth_a_look(way: &Way) -> bool {
    let elsewhere =
        ["/map/", "/weather", "/locations", "/photos/towns", "/app/", "/helper/", "/hub/updates", "/backups/"];
    way.method == "GET" && !elsewhere.iter().any(|start| way.path.starts_with(start))
}

fn ids_in(answer: &[u8]) -> BTreeSet<String> {
    let text = String::from_utf8_lossy(answer);
    let pieces = text.split(|it: char| !it.is_ascii_hexdigit() && it != '-');
    pieces.filter(|piece| piece.len() == 36 && Uuid::parse_str(piece).is_ok()).map(str::to_owned).collect()
}

/// The blanks that are not for an id.
const IS_SMALL: &[&str] = &[
    "of",
    "audience",
    "space",
    "index",
    "number",
    "page",
    "version",
    "line",
    "size",
    "sort",
    "area",
    "source",
    "part",
    "x",
    "y",
    "level",
    "fingerprint",
    "target",
    "path",
    "*path",
];

/// What can stand in a blank that is not for an id.
fn small_words(who: &Somebody, blank: &str) -> Option<Vec<String>> {
    let words: Vec<&str> = match blank {
        "of" | "audience" | "space" => who.audiences.iter().map(String::as_str).collect(),
        "index" => vec!["0", "1", "2", "3"],
        "number" | "page" | "version" | "line" => vec!["0", "1"],
        "size" => vec!["small", "large"],
        "sort" => vec!["screenshot", "document", "receipt"],
        "area" => vec!["calendars", "files", "albums", "screens", "things", "contacts", "wiki"],
        "source" => vec!["home", "files", "mail", "posts", "wiki", "memos", "conversations"],
        "part" => vec!["mail", "calendar"],
        blank if IS_SMALL.contains(&blank) => vec![],
        _ => return None,
    };
    Some(words.into_iter().map(str::to_owned).collect())
}

/// Goes through every address and then through those that need an id, with the ids that turned up before.
async fn looks_at_everything(who: &Somebody, ways: &[Way], child: &str) -> Seen {
    looks_again(who, ways, child, None).await
}

/// Looks at everything that they saw before, and at some of each kind of what there is since.
async fn looks_again(who: &Somebody, ways: &[Way], child: &str, before: Option<&Seen>) -> Seen {
    const NEW: usize = 20;
    let mut seen = Seen { ids: before.map(|before| before.ids.clone()).unwrap_or_default(), ..Seen::default() };
    let queries = queries(who, child);
    let looks: Vec<&Way> = ways.iter().filter(|way| is_worth_a_look(way)).collect();
    for (path, body) in questions(who) {
        let answer = serde_json::to_vec(&who.does("POST", path, body.clone()).await).unwrap();
        seen.add(format!("{path} {body}"), area_of(path), answer);
    }
    let mut asked = HashSet::new();
    // The ids of some things are only in the answers about others, such as those of the mails in a conversation.
    for blanks in [0, 1, 1, 2, 3] {
        let mut asks = BTreeSet::new();
        for way in looks.iter().filter(|way| way.blanks().len() == blanks) {
            // Nobody said which ids there are, so it could be any of them.
            let all = || seen.ids.values().flatten().cloned().collect();
            let mut ids = seen.ids.get(&way.area()).cloned().unwrap_or_else(all);
            if let Some(before) = before {
                let known: HashSet<&String> = before.ids.values().flatten().collect();
                let mut new = 0;
                ids.retain(|id| {
                    new += usize::from(!known.contains(id));
                    known.contains(id) || new <= NEW
                });
            }
            let mut paths = vec![Vec::<String>::new()];
            for blank in way.blanks() {
                let words = small_words(who, blank).unwrap_or_else(|| ids.iter().cloned().collect());
                let mut longer = Vec::new();
                for path in &paths {
                    let of = path.iter().rfind(|part| part.len() == 36);
                    // An id belongs to the one before it if the hub names them in the same answer.
                    let fits = |word: &&String| of.is_none_or(|of| word.len() != 36 || seen.goes_with(of, word));
                    longer.extend(words.iter().filter(fits).map(|word| [&path[..], &[word.clone()]].concat()));
                }
                paths = longer;
            }
            asks.extend(paths.iter().map(|path| way.filled(&path.iter().map(String::as_str).collect::<Vec<_>>())));
        }
        if let Some(before) = before.filter(|_| blanks == 1) {
            asks.extend(before.answers.keys().filter(|path| !path.contains(['?', ' '])).cloned());
        }
        asks.retain(|path| asked.insert(path.clone()));
        let asks = asks.into_iter().flat_map(|path| {
            // Whose space it is matters only where nothing else says so.
            match blanks {
                0 => queries.iter().map(|query| (path.clone(), query.clone())).collect::<Vec<_>>(),
                _ => vec![(path, format!("time_zone={ZONE}&since=2020-01-01T00:00:00Z"))],
            }
        });
        let answers: Vec<_> = futures::stream::iter(asks)
            .map(async |(path, query)| {
                let answer = who.ask("GET", &format!("{path}?{query}"), None).await;
                (path, query, answer)
            })
            .buffer_unordered(AT_ONCE)
            .collect()
            .await;
        for (path, query, answer) in answers {
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => {
                    if blanks == 0 {
                        println!("{} {path}: {error:.200}", who.name);
                    }
                    continue;
                }
            };
            let (area, space) = (area_of(&path), query.split('&').next().unwrap());
            let name = if blanks == 0 { format!("{path}?{space}") } else { path };
            seen.add(name, area, answer);
        }
    }
    // These go by name, and a table can have the same name for several people.
    let tables: Value = serde_json::from_slice(&who.ask("GET", "/tables", None).await.unwrap()).unwrap();
    let paths = tables.as_array().unwrap().iter().map(|table| table_called(table["name"].as_str().unwrap()));
    let answers = futures::stream::iter(paths.collect::<Vec<_>>()).map(async |path| {
        let answer = who.ask("GET", &path, None).await.unwrap();
        (path, answer)
    });
    seen.answers.extend(answers.buffer_unordered(AT_ONCE).collect::<Vec<_>>().await);
    seen
}

/// With as many rows as the hub gives at once, because the newest come first and a lot is made here.
fn table_called(name: &str) -> String {
    format!("/tables/rows?time_zone={ZONE}&most={MOST_TABLE_ROWS}&name={name}")
}

/// Adds the ids of what somebody can see by now and could not when they looked, such as what the hub has done for everyone.
async fn catches_up(who: &Somebody, ways: &[Way], child: &str, seen: &mut Seen) {
    let queries = queries(who, child);
    for way in ways.iter().filter(|way| is_worth_a_look(way) && way.blanks().is_empty()) {
        for query in &queries {
            if let Ok(answer) = who.ask("GET", &format!("{}?{query}", way.path), None).await {
                seen.ids.entry(way.area()).or_default().extend(ids_in(&answer));
            }
        }
    }
}

/// Which kind of thing an address is about.
fn area_of(path: &str) -> String {
    let parts = path.split('/').map(|part| if part.len() == 36 { "{id}" } else { part });
    Way { path: parts.collect::<Vec<_>>().join("/"), method: "GET" }.area()
}

impl Seen {
    /// What can stand in the first blank for an id of an address, because the hub answered for it.
    fn opens(&self, way: &Way) -> BTreeSet<String> {
        let parts: Vec<_> = way.path.split('/').collect();
        let Some(at) =
            parts.iter().position(|part| part.starts_with('{') && !IS_SMALL.contains(&&part[1..part.len() - 1]))
        else {
            return BTreeSet::new();
        };
        let ids = self.answers.keys().filter_map(|path| {
            let path: Vec<_> = path.split(['/', '?']).collect();
            let fits = path.iter().zip(&parts[..at]).all(|(a, b)| a == b || b.starts_with('{'));
            path.get(at).filter(|id| fits && id.len() == 36).map(|id| id.to_string())
        });
        ids.collect()
    }

    fn add(&mut self, path: String, area: String, answer: Vec<u8>) {
        let (ids, opened) = (ids_in(&answer), ids_in(path.as_bytes()));
        for of in &opened {
            self.goes.entry(of.clone()).or_default().extend(ids.iter().cloned());
        }
        self.ids.entry(area).or_default().extend(ids.into_iter().chain(opened));
        self.answers.insert(path, answer);
    }

    fn goes_with(&self, of: &str, id: &str) -> bool {
        self.goes.get(of).is_some_and(|ids| ids.contains(id))
    }

    /// Where a word turned up.
    fn around(&self, path: &str, word: &str) -> String {
        around(&String::from_utf8_lossy(&self.answers[path]), word)
    }

    fn mentions(&self, word: &str) -> Vec<&str> {
        let word = word.as_bytes();
        let has = |answer: &[u8]| answer.windows(word.len()).any(|part| part.eq_ignore_ascii_case(word));
        self.answers.iter().filter(|(_, answer)| has(answer)).map(|(path, _)| path.as_str()).collect()
    }
}

/// Emil, who runs the hub, Anna, and Leo, who is a child. Emil and Anna are in a group that Leo is not in.
async fn household(hub: &TestHub) -> [Somebody; 3] {
    let emil = owner(hub).await;
    let mut others = Vec::new();
    for (name, password, is_child) in [("Anna", "battery staple", false), ("Leo", "paper clips", true)] {
        let person = emil.add_person(name).await.unwrap();
        let link: HubLink = emil.invite(person.id, is_child).await.unwrap().link.parse().unwrap();
        let found = FoundHub::from_link(&link).await.unwrap();
        others.push(found.sign_up(&link, form(&name.to_lowercase(), name, password)).await.unwrap());
    }
    let [anna, leo] = others.try_into().ok().unwrap();
    let both = [emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id];
    // Without that, Leo would have no mailbox and no app that anybody could get at.
    let child = leo.me().await.unwrap().person.id;
    emil.set_child_rule(child, ChildArea::Connections, ChildRule::Allow).await.unwrap();
    let parents = emil.add_group("Parents".into(), both.to_vec()).await.unwrap().id.to_string();
    let everyone = |more: &[&String]| {
        ["private", "home"].map(str::to_owned).into_iter().chain(more.iter().map(|it| it.to_string())).collect()
    };
    [
        Somebody { name: "Emil", session: emil, words: vec!["quokkaemil", SHARED], audiences: everyone(&[&parents]) },
        Somebody { name: "Anna", session: anna, words: vec!["quokkaanna", SHARED], audiences: everyone(&[&parents]) },
        Somebody { name: "Leo", session: leo, words: vec!["quokkaleo"], audiences: everyone(&[]) },
    ]
}

/// In what Emil and Anna share without Leo.
const SHARED: &str = "quokkaparents";
const WORDS: [&str; 4] = ["quokkaemil", "quokkaanna", "quokkaleo", SHARED];
/// In what Emil and Anna say to each other in a chat without the assistant. Not even the hub can read that.
const SAID: &str = "quokkasaid";

/// What a request has to say to get anywhere. `$id` is one of the ids of somebody else, from the areas that are named, or a
/// group that somebody is not in. `$child` is somebody whom everyone at home knows. A request without anything here is
/// tried without a body and with an empty one.
const TRIES: &[(&str, &str, &[&str], &str)] = &[
    // Making it visible to more people, or taking it over.
    ("PUT", "/ai/autonomy/area", &["mail/mailboxes"], r#"{"topic":"mail/$id","level":"helps_out"}"#),
    ("PUT", "/shares/{area}/{item}/audience", &[], r#"{"audience":"home"}"#),
    ("PUT", "/files/{id}/edit", &[], r#"{"turns":1}"#),
    ("PATCH", "/files/{id}", &[], r#"{"name":"mine.txt","move_to":{"space":"home","parent":null}}"#),
    ("POST", "/files/{id}/copy", &[], r#"{"space":"private","parent":null}"#),
    ("POST", "/files/{id}/tags", &[], r#"{"who":{"person":"$child"}}"#),
    ("PUT", "/files/{id}/sort", &[], r#""screenshot""#),
    ("PATCH", "/albums/{id}", &[], r#"{"name":"mine"}"#),
    ("POST", "/folders", &["files", "folders"], r#"{"space":"private","parent":"$id","name":"in yours"}"#),
    ("PUT", "/folders", &["files", "folders"], r#"{"space":"private","parent":"$id","name":"in yours"}"#),
    ("PUT", "/photos/home", &["files"], r#"{"photo":"$id"}"#),
    ("PUT", "/photos/facts", &["files"], r#"[{"id":"$id","place":{"at":[1.0,2.0]}}]"#),
    ("POST", "/papers", &["files"], r#"{"files":["$id"]}"#),
    ("POST", "/papers/{id}/accept", &[], r#"[{"proposal":"$id"}]"#),
    ("POST", "/posts", &["files"], r#"{"text":"look","photos":["$id"]}"#),
    ("PATCH", "/posts/{id}", &[], r#"{"text":"mine","audience":"home"}"#),
    ("PUT", "/calendars/{id}", &[], r##"{"version":1,"name":"mine","color":"#000000"}"##),
    ("POST", "/calendars/{id}/share", &[], r#"{"audience":"home"}"#),
    ("POST", "/to-dos", &["to-dos"], r#"{"name":"in yours","list":"$id"}"#),
    ("POST", "/to-dos/lists", &["calendar/events"], r#"{"audience":"private","name":"mine","event":"$id"}"#),
    ("POST", "/to-dos/{id}/tick", &[], r#"{"is_done":true}"#),
    ("POST", "/to-dos/{id}/judge", &[], r#"{"is_wrong":true}"#),
    ("POST", "/calendars/{id}/import?time_zone=UTC", &[], r#""BEGIN:VCALENDAR""#),
    (
        "POST",
        "/calendars",
        &["calendars"],
        r##"{"audience":"private","name":"all","color":"#000000","content":{"type":"combined","calendars":["$id"]}}"##,
    ),
    (
        "POST",
        "/calendar/events?time_zone=UTC",
        &["calendars"],
        r#"{"calendar":"$id","title":"in yours","when":{"type":"days","first":"2026-05-04","last":"2026-05-04"}}"#,
    ),
    (
        "PUT",
        "/calendar/events/{id}?time_zone=UTC",
        &["calendars"],
        r#"{"version":1,"details":{"calendar":"$id","title":"mine","when":{"type":"days","first":"2026-05-04","last":"2026-05-04"}}}"#,
    ),
    ("POST", "/calendar/events/{id}/delete?time_zone=UTC", &[], r#"{"scope":"all"}"#),
    (
        "POST",
        "/calendar/agenda",
        &["calendars"],
        r#"{"from":"2020-01-01","to":"2030-01-01","time_zone":"UTC","calendars":["$id"]}"#,
    ),
    (
        "POST",
        "/attachments/{source}/{id}",
        &["calendar/events", "files", "contacts", "mail/threads", "posts"],
        r#"{"add":[{"type":"web","address":"https://mine.example/"}]}"#,
    ),
    (
        "POST",
        "/attachments/{source}/{id}",
        &["calendar/events", "files"],
        r#"{"remove":[{"type":"thing","source":"files","id":"$id"}]}"#,
    ),
    (
        "PUT",
        "/contacts/{id}",
        &[],
        r#"{"id":"$id","audience":"home","name":"mine","phones":[],"emails":[],"addresses":[],"links":[]}"#,
    ),
    (
        "POST",
        "/contacts",
        &["contacts"],
        r#"{"id":"$id","audience":"home","name":"mine","phones":[],"emails":[],"addresses":[],"links":[]}"#,
    ),
    ("PUT", "/contacts/{id}/people/{person}", &[], r#"{"role":"mine"}"#),
    ("PUT", "/people/{id}/at-home", &["contacts"], r#"{"at_home":true}"#),
    ("PUT", "/things/{id}/fields", &[], r#"{"of":"home","title":"mine","is":"mine"}"#),
    ("PUT", "/contacts/{id}/picture/found", &[], r#"{"page":"https://quokka.example/team"}"#),
    ("PUT", "/places/{id}/shown", &[], r#"{"clock":true,"weather":true}"#),
    ("POST", "/connectors/{id}", &[], r#"{"name":"mine","audience":"home","rights":{"read":"allow"}}"#),
    ("POST", "/connectors/{id}/begin", &[], r#"{"port":47653}"#),
    ("POST", "/packages/{id}/add", &[], r#"{"paths":["SKILL.md"],"audience":"private"}"#),
    ("PUT", "/places/{id}", &[], r#"{"audience":"home","name":"mine","address":"","latitude":1.0,"longitude":2.0}"#),
    (
        "POST",
        "/wiki/pages",
        &["wiki", "wiki/pages"],
        r#"{"of":"private","id":"$id","folder":"","name":"mine","about":"","always":false,"private":false,"text":"mine","version":1}"#,
    ),
    (
        "POST",
        "/wiki/{of}/sources",
        &["files", "calendar/events", "contacts"],
        r#"{"thing":{"source":"home","id":"$id"}}"#,
    ),
    ("POST", "/wiki/{of}/sources", &["files"], r#"{"thing":{"source":"files","id":"$id"}}"#),
    ("POST", "/wiki/{of}/sources", &["mail/threads"], r#"{"thing":{"source":"mail","id":"$id"}}"#),
    (
        "POST",
        "/wiki/{of}/table?name=entities",
        &["calendar/events", "contacts"],
        r#"{"change":"remove","key":["$id"]}"#,
    ),
    ("POST", "/mail/drafts", &["mail/threads"], r#"{"begins":{"answer":"$id"}}"#),
    ("POST", "/mail/drafts", &["mail/threads"], r#"{"begins":{"pass_on":"$id"}}"#),
    ("POST", "/mail/drafts", &["mail/mailboxes"], r#"{"mailbox":"$id"}"#),
    ("POST", "/mail/threads/find", &["mail/mailboxes"], r#"{"mailbox":"$id"}"#),
    ("POST", "/mail/threads/find", &["mail/labels"], r#"{"place":{"in":"label","which":"$id"}}"#),
    ("POST", "/mail/threads/change", &["mail/threads"], r#"{"threads":["$id"],"change":{"do":"move","to":"trash"}}"#),
    ("POST", "/mail/threads/erase", &["mail/threads"], r#"{"threads":["$id"]}"#),
    ("POST", "/mail/threads/erase", &["mail/mailboxes"], r#"{"all":{"role":"trash","mailbox":"$id"}}"#),
    ("POST", "/mail/mails/{id}/files/{index}/keep", &[], r#"{"space":"private","parent":null}"#),
    ("POST", "/mail/mails/{id}/invitation", &[], r#"{"answer":"yes","words":""}"#),
    ("PUT", "/mail/drafts/{id}", &[], r#"{"mailbox":"$id","to":[],"cc":[],"bcc":[],"subject":"mine","text":"mine"}"#),
    ("PUT", "/mail/mailboxes/{id}", &[], r#"{"name":"mine","signature":"mine","access":"send"}"#),
    (
        "PUT",
        "/mail/mailboxes/{id}/away",
        &[],
        r#"{"from":"2026-01-01T00:00:00Z","until":null,"text":"mine","only_known":false}"#,
    ),
    ("PUT", "/mail/rules/{id}", &[], r#"{"fits":{"words":["mine"]},"changes":[{"do":"move","to":"trash"}]}"#),
    (
        "POST",
        "/mail/rules",
        &["mail/mailboxes"],
        r#"{"details":{"mailbox":"$id","fits":{"words":["a"]},"changes":[{"do":"move","to":"trash"}]}}"#,
    ),
    (
        "POST",
        "/mail/rules/try",
        &["mail/mailboxes"],
        r#"{"mailbox":"$id","fits":{"words":["a"]},"changes":[{"do":"move","to":"trash"}]}"#,
    ),
    ("PUT", "/mail/labels/{id}", &[], r#"{"name":"mine"}"#),
    ("PUT", "/mail/templates/{id}", &[], r#"{"name":"mine","subject":"mine","text":"mine"}"#),
    ("PATCH", "/ai/conversations/{id}", &[], r#"{"title":"mine"}"#),
    ("PATCH", "/ai/projects/{id}", &[], r#"{"name":"mine","audience":"home"}"#),
    ("POST", "/ai/projects/{id}/things", &["files"], r#"{"things":["$id"]}"#),
    ("PATCH", "/ai/schedules/{id}", &[], r#"{"enabled":false}"#),
    ("POST", "/ai/conversations", &["ai/projects"], r#"{"title":"in yours","project":"$id"}"#),
    ("POST", "/ai/conversations/{id}/messages", &[], r#"{"content":[{"type":"text","text":"What did they say?"}]}"#),
    (
        "POST",
        "/ai/messages",
        &["ai/projects"],
        r#"{"conversation":{"project":"$id"},"message":{"content":[{"type":"text","text":"What is it about?"}]}}"#,
    ),
    ("PUT", "/ai/in-view", &["ai/conversations"], r#"{"conversation":"$id"}"#),
    ("PUT", "/ai/ready", &["ai/conversations"], r#"{"conversation":"$id"}"#),
    ("PUT", "/ai/ready", &["ai/projects"], r#"{"project":"$id"}"#),
    ("POST", "/ai/notifications/read", &["ai/notifications"], r#"{"ids":["$id"]}"#),
    ("POST", "/ai/calls/{id}/answer", &[], r#"{"type":"allow_once"}"#),
    ("POST", "/ai/ideas/{id}/answer", &[], r#"{"type":"allow_once"}"#),
    ("PUT", "/ai/sharing/check/{id}", &[], r#""as_it_was""#),
    ("POST", "/ai/computer/asked/{id}", &[], r#"{"went":"well","answer":null}"#),
    ("POST", "/ai/computer/calls/{id}", &[], r#"{"output":"mine","failed":false}"#),
    ("POST", "/ai/computer/news/{conversation}", &["ai/conversations"], r#"{"text":"mine","now":true}"#),
    ("POST", "/ai/computers/{id}/ask", &[], r#"{"for":"names","folder":"/"}"#),
    ("POST", "/ai/computers/{id}/keep", &[], r#"{"folder":"/","path":"mine.txt"}"#),
    ("PUT", "/ai/computers/{id}/open-to", &[], r#"{"audience":"home"}"#),
    (
        "POST",
        "/ai/sharing/check",
        &["files"],
        r#"{"kind":"post","text":"","files":["$id"],"reach":{"audience":"home"}}"#,
    ),
    // Undoing what somebody else did from a notice, as if it had been on their own screen.
    ("POST", "/notices/take-back", &["contacts"], r#"{"id":"contacts:earlier","with":{"contacts":["$id"]}}"#),
    ("POST", "/notices/take-back", &["features"], r#"{"id":"features:a","with":{"still_open":"$id","answer":"mine"}}"#),
    ("POST", "/notices/take-back", &["papers"], r#"{"id":"letters:a","with":{"paper":"$id","proposals":["$id"]}}"#),
    ("POST", "/notices/take-back", &["mail/threads"], r#"{"id":"mail:a","with":{"needs_no_answer":"$id"}}"#),
    ("POST", "/notices/take-back", &["mail/drafts"], r#"{"id":"mail:a","with":{"send_again":"$id"}}"#),
    ("POST", "/notices/take-back", &["calendar/events"], r#"{"id":"day:a","with":"$id"}"#),
    // What people want the hub to be able to do.
    ("PUT", "/features/{id}", &[], r#"{"title":"mine","missing":"mine","idea":"mine","audience":"home"}"#),
    (
        "PUT",
        "/features/{id}/restore",
        &[],
        r#"{"id":"$id","audience":"home","title":"mine","missing":"","idea":"","state":"open","answer":"","settled_at":null,"reasons":[],"on_github":null}"#,
    ),
    ("PUT", "/features/{id}/state", &[], r#"{"state":"done"}"#),
    ("POST", "/features/{id}/issue", &[], r#"{"title":"mine","body":"mine"}"#),
    // Chats between people. The hub cannot read what is said there, and keeps others out all the same.
    ("POST", "/chats/{id}/call", &[], r#"{"call":"$id","video":false,"part":"AAAAAAAAAAAAAAAAAAAAAA","terms":{}}"#),
    ("PUT", "/chats/{id}/ai/model", &[], r#"{"model":null}"#),
    ("PUT", "/chats/{id}/ai/effort", &[], r#"{"effort":"low"}"#),
    ("POST", "/chats/{id}/letters", &[], r#"{"id":"$id","epoch":0,"data":"AAAA"}"#),
    ("POST", "/chats/{id}/read", &[], r#"{"number":1}"#),
    ("POST", "/chats/{id}/signals", &[], r#"{"epoch":0,"about":null,"data":"AAAA"}"#),
    ("PUT", "/chats/{id}/positions/{share}", &[], r#"{"epoch":0,"until":"2030-01-01T00:00:00Z","data":"AAAA"}"#),
    ("POST", "/chats/{id}/guests/links", &[], r#"{"id":"$id","key":"AAAA","card":"AAAA","relay":"","until":null}"#),
    ("PUT", "/chats/{id}/guests/{guest}", &[], r#""admit""#),
    ("PUT", "/chats/{id}/guests/{guest}/room", &[], r#""AAAA""#),
    ("PUT", "/old-chats/{id}", &[], r#"{"version":1,"data":"AAAA","pages":[],"files":null}"#),
    // Other parts of the house.
    ("POST", "/house/rooms", &[], r#"{"name":"mine","floor":"$id"}"#),
    ("PATCH", "/house/rooms/{id}", &[], r#"{"name":"mine","floor":null,"at":0}"#),
    ("PATCH", "/house/floors/{id}", &[], r#"{"name":"mine","at":0}"#),
    ("PUT", "/house/rooms/{id}/heating", &[], r#"{"sensors":["$id"],"heaters":["$id"],"target":21}"#),
    ("POST", "/house/scenes", &[], r#"{"name":"mine","room":"$id","devices":[{"device":"$id","to":[{"do":"off"}]}]}"#),
    ("PUT", "/house/scenes/{id}", &[], r#"{"name":"mine","devices":[{"device":"$id","to":[{"do":"off"}]}]}"#),
    (
        "POST",
        "/house/schedules",
        &[],
        r#"{"device":"$id","changes":[{"at":"06:30","to":[{"device":"$id","to":[{"do":"off"}]}]}]}"#,
    ),
    ("PUT", "/house/schedules/{id}", &[], r#"{"device":"$id","changes":[]}"#),
    ("POST", "/house/appliances", &[], r#"{"name":"mine","kind":"light","parts":["$id"],"room":"$id"}"#),
    ("PATCH", "/house/appliances/{id}", &[], r#"{"kind":"fan","parts":["$id"]}"#),
    ("POST", "/house/{id}/do", &[], r#"{"do":"turn_on","to":null,"confirmed":true}"#),
    ("POST", "/house/{id}/playing", &[], r#"{"files":["$id"],"seconds":8,"at":0}"#),
    ("PATCH", "/house/{id}/playing", &[], r#"{"at":1,"seconds":8,"is_paused":true}"#),
    ("PUT", "/electricity/meter", &[], r#"{"device":"$id"}"#),
    ("POST", "/house/adding/{id}/air", &[], r#"{"first":0,"heard":[]}"#),
    ("POST", "/house/automations", &["house/automations"], r#"{"id":"$id","name":"mine","why":"mine"}"#),
    ("POST", "/house/automations/{id}/devices/{device}/do", &[], r#"{"do":"on","confirmed":true}"#),
    ("POST", "/house/automations/preview", &["house/automations"], r#"{"id":"$id","is_on":false}"#),
    (
        "POST",
        "/house/automations/check",
        &["house/automations"],
        r#"{"id":"$id","audience":"private","code":"let mine = 1;"}"#,
    ),
    ("PUT", "/homes/{id}/found", &[], r#"{"person":"$child","on":true}"#),
    ("PUT", "/accounts/services/{id}", &[], r#"{"id":"mine","secret":null}"#),
    ("POST", "/calendar/accounts/{id}/calendars", &[], r#"{"audience":"home","addresses":["$id"]}"#),
    (
        "POST",
        "/calendars/{id}/touch",
        &[],
        r#"{"with":null,"title":"mine","when":null,"repeat":null,"time_zone":"UTC"}"#,
    ),
    ("PUT", "/calendar/events/{id}/guests/{contact}/reply", &[], r#""yes""#),
    // Naming something of somebody else as if it were one's own.
    ("PUT", "/background", &["files"], r#"{"kind":"photo","id":"$id"}"#),
    (
        "PUT",
        "/contacts/known",
        &["contacts"],
        r#"{"address":"$id@people.example","who":{"known":"$id"},"relation":null}"#,
    ),
    ("POST", "/wiki/settle", &["wiki", "wiki/pages"], r#"{"of":"private","page":"$id","right":0,"wrong":1}"#),
    ("POST", "/home/page/opened", &["files"], r#"{"thing":{"kind":"photo","id":"$id"}}"#),
    (
        "POST",
        "/uploads",
        &["files", "folders"],
        r#"{"space":"private","parent":"$id","name":"mine.txt","mime":"text/plain","size":4,"content":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","modified_at":null}"#,
    ),
    (
        "POST",
        "/uploads",
        &["files"],
        r#"{"space":"private","parent":null,"name":"mine.txt","mime":"text/plain","size":4,"content":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","modified_at":null,"replaces":{"file":"$id","content":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}}"#,
    ),
    ("POST", "/search", &["circles"], r#"{"text":"quokka","most":100,"source_for":"$id"}"#),
    ("GET", "/files?space=private&parent=$id", &["files", "folders"], ""),
    ("GET", "/files?space=home&parent=$id", &["files", "folders"], ""),
    ("GET", "/to-dos?kind=file&id=$id", &["files"], ""),
    ("GET", "/to-dos?kind=event&id=$id", &["calendar/events"], ""),
    ("GET", "/to-dos?kind=mail&id=$id", &["mail/threads", "mail/mails"], ""),
    // Putting something into a group that they are not in.
    ("POST", "/folders", &["circles"], r#"{"space":"$id","parent":null,"name":"in yours"}"#),
    ("PUT", "/folders", &["circles"], r#"{"space":"$id","parent":null,"name":"in yours"}"#),
    ("POST", "/albums", &["circles"], r#"{"space":"$id","name":"in yours"}"#),
    (
        "POST",
        "/uploads",
        &["circles"],
        r#"{"space":"$id","parent":null,"name":"mine.txt","mime":"text/plain","size":4,"content":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","modified_at":null}"#,
    ),
    ("PUT", "/photos/order/spaces", &["circles"], r#"{"space":"$id","on":true,"waits":null}"#),
    ("POST", "/calendars", &["circles"], r##"{"audience":"$id","name":"in yours","color":"#000000"}"##),
    (
        "POST",
        "/contacts",
        &["circles"],
        r#"{"id":"01a2b377-85a7-7019-b641-6827c3826a79","audience":"$id","name":"in yours","phones":[],"emails":[],"addresses":[],"links":[]}"#,
    ),
    ("PUT", "/things/$child/fields", &["circles"], r#"{"of":"$id","title":"in yours","is":"mine"}"#),
    (
        "POST",
        "/places",
        &["circles"],
        r#"{"audience":"$id","name":"mine","address":"","latitude":1.0,"longitude":2.0}"#,
    ),
    ("POST", "/wiki/memos", &["circles"], r#"{"of":"$id","text":"in yours"}"#),
    (
        "POST",
        "/wiki/pages",
        &["circles"],
        r#"{"of":"$id","id":null,"folder":"","name":"in yours","about":"","always":true,"private":false,"text":"mine"}"#,
    ),
    (
        "POST",
        "/wiki/pages/bring",
        &["circles"],
        r#"{"page":{"of":"$id","id":null,"folder":"","name":"in yours","about":"","always":true,"private":false,"text":"mine"},"files":[]}"#,
    ),
    ("POST", "/ai/projects", &["circles"], r#"{"name":"in yours","audience":"$id"}"#),
    ("POST", "/features", &["circles"], r#"{"title":"in yours","missing":"mine","idea":"mine","audience":"$id"}"#),
    (
        "POST",
        "/data?to=$id",
        &["circles"],
        r#"{"format":1,"person":"$child","audience":"private","parts":[],"tables":[],"on_top":[]}"#,
    ),
    ("PUT", "/apps/{id}", &[], r#"{"areas":{"files":"write"},"private":true}"#),
    ("POST", "/access", &["files", "calendar/events", "contacts"], r#"{"source":"home","id":"$id"}"#),
    ("POST", "/access", &["files"], r#"{"source":"files","id":"$id"}"#),
    ("POST", "/access", &["mail/threads"], r#"{"source":"mail","id":"$id"}"#),
    ("POST", "/access", &["ai/conversations"], r#"{"source":"conversations","id":"$id"}"#),
    ("POST", "/access/now", &["files"], r#"[{"source":"files","id":"$id"}]"#),
    ("POST", "/search/entry", &["files", "contacts", "calendar/events"], r#"{"source":"home","id":"$id"}"#),
    ("POST", "/search/entry", &["files"], r#"{"source":"files","id":"$id"}"#),
    ("POST", "/search/entry", &["mail/threads"], r#"{"source":"mail","id":"$id"}"#),
];

/// People look after others, let them in and out and choose who is in a group, so these change something of somebody
/// else on purpose. Other tests look at who may. Only whoever sees somebody can say that they belong to this home.
fn is_about_people(way: &Way) -> bool {
    if way.path == "/people/{id}/at-home" {
        return false;
    }
    ["/people", "/auth", "/circles", "/setup", "/emergency-access", "/restore-points", "/hub", "/backups", "/devices"]
        .iter()
        .any(|start| way.path.starts_with(start))
}

/// Somebody tries everything that there is with the ids of what somebody else keeps. Whatever they get back has to be
/// what they get for something that does not exist, so that they do not even learn that it is there.
///
/// Some things get their id from whoever makes them. With those, an id that is taken is one that is taken, and `making`
/// tries them after everything else, because from then on there is something with that id.
async fn tries_everything(
    who: &Somebody,
    ways: &[Way],
    mine: &Seen,
    theirs: &Seen,
    child: &str,
    making: bool,
) -> Vec<String> {
    let known: HashSet<&String> = mine.ids.values().flatten().collect();
    let hidden = |area: &str| -> Vec<String> {
        let ids = theirs.ids.get(area).into_iter().flatten();
        ids.filter(|id| !known.contains(id)).cloned().collect()
    };
    let everything: BTreeSet<String> = theirs.ids.keys().flat_map(|area| hidden(area)).collect();
    // Where it could be any of them, some of each kind are enough: the oldest and the newest ones.
    let some = |area: &String| {
        let ids = hidden(area);
        let newest = ids.len().saturating_sub(2).max(2);
        [&ids[..ids.len().min(2)], ids.get(newest..).unwrap_or_default()].concat()
    };
    let some: BTreeSet<String> = theirs.ids.keys().flat_map(some).collect();
    // The method, the path and the body, with `$id` where an id of somebody else goes, and `$2` for another one.
    let mut tries: BTreeMap<(String, String, Option<String>), Vec<(String, String)>> = BTreeMap::new();
    for way in ways.iter().filter(|way| !is_about_people(way) && !way.path.contains("/map/")) {
        let with_body = TRIES.iter().filter(|(method, path, ..)| *method == way.method && is_at(path, way));
        let mut bodies: Vec<(&str, &[&str], Option<&str>)> =
            with_body.map(|(_, path, areas, body)| (*path, *areas, Some(*body))).collect();
        let for_ids = way.blanks().iter().filter(|blank| small_words(who, blank).is_none()).count();
        if bodies.is_empty() && for_ids > 0 {
            bodies = vec![(&way.path, &[], None)];
            if way.method != "GET" && way.method != "DELETE" {
                bodies.push((&way.path, &[], Some("{}")));
            }
        }
        for (path, areas, body) in bodies {
            let mut ids: Vec<String> = match areas {
                [] => hidden(&way.area()),
                areas => areas.iter().flat_map(|area| hidden(area)).collect(),
            };
            // Nobody showed where these come from, so it could be any of them.
            if ids.is_empty() {
                ids = some.iter().cloned().collect();
            }
            let alone = || ids.iter().map(|id| (id.clone(), String::new())).collect::<Vec<_>>();
            // What goes into the blanks for ids, and the ids of somebody else for that.
            let mut fills: Vec<(Vec<String>, Vec<(String, String)>)> = Vec::new();
            if for_ids < 2 {
                fills.push((vec!["$id".into()], alone()));
            } else {
                let opens = theirs.opens(way).into_iter().filter(|id| !known.contains(id)).collect::<Vec<_>>();
                let pairs = opens.iter().flat_map(|first| {
                    let goes = move |second: &&String| *second != first && theirs.goes_with(first, second);
                    everything.iter().filter(goes).map(move |second| (first.clone(), second.clone()))
                });
                fills.push((vec!["$id".into(), "$2".into()], pairs.collect()));
                // Something of theirs in something of one's own, and the other way round.
                for own in mine.opens(way).iter().take(2) {
                    let all = some.iter().map(|id| (id.clone(), String::new()));
                    fills.push((vec![own.clone(), "$id".into()], all.collect()));
                    let opens = opens.iter().map(|id| (id.clone(), String::new()));
                    fills.push((vec!["$id".into(), own.clone()], opens.collect()));
                }
            }
            for (fill, ids) in fills {
                let mut fill = fill.into_iter();
                let mut paths = vec![path.to_owned()];
                for blank in way.blanks() {
                    let words = small_words(who, blank)
                        .unwrap_or_else(|| vec![fill.next().unwrap_or_else(|| Uuid::now_v7().to_string())]);
                    let filled = |path: &String| -> Vec<String> {
                        words.iter().map(|word| path.replacen(&format!("{{{blank}}}"), word, 1)).collect()
                    };
                    paths = paths.iter().flat_map(filled).collect();
                }
                for path in paths {
                    let path = path.replace("$child", child);
                    let body = body.filter(|body| !body.is_empty()).map(|body| body.replace("$child", child));
                    tries.entry((way.method.into(), path, body)).or_default().extend(ids.iter().cloned());
                }
            }
        }
    }
    let count: usize = tries.values().map(Vec::len).sum();
    println!("{} tries {count} requests, {} of them different", who.name, tries.len());
    let queries = &queries(who, child)[0];
    // For some, the hub waits a moment whether it hears of them yet. So the last ones all wait at once.
    let turns = Semaphore::new(AT_ONCE);
    let ask = async |method: &str, path: &str, body: &Option<String>, (id, second): &(String, String)| {
        let path = path.replace("$id", id).replace("$2", second);
        let path = if method == "GET" && !path.contains('?') { format!("{path}?{queries}") } else { path };
        let body = body.as_ref().map(|body| serde_json::from_str::<Value>(&body.replace("$id", id)).unwrap());
        let turn = turns.acquire().await.unwrap();
        let answer = who.ask(method, &path, body.as_ref()).await;
        drop(turn);
        let same = |text: &str| match second.as_str() {
            "" => text.replace(id, "ID"),
            second => text.replace(id, "ID").replace(second, "ID"),
        };
        answer.map(|answer| same(&String::from_utf8_lossy(&answer))).map_err(|error| same(&error))
    };
    let everything = &everything;
    let found = futures::stream::iter(tries)
        .map(async |((method, path, body), ids)| {
            let new = || Uuid::now_v7().to_string();
            let nothing = ask(&method, &path, &body, &(new(), new())).await;
            let mut found = Vec::new();
            if let Err(error) = &nothing
                && error.contains("Failed to ")
            {
                found.push(format!("TRIES needs what the hub understands for {method} {path}: {error}"));
            }
            let makes_something = method != "GET" && nothing.is_ok();
            if makes_something != making {
                return found;
            }
            // What makes something is only tried one after the other.
            let answers = futures::stream::iter(BTreeSet::from_iter(ids))
                .map(async |id| (ask(&method, &path, &body, &id).await, id))
                .buffered(if making { 1 } else { AT_ONCE });
            for (answer, id) in answers.collect::<Vec<_>>().await {
                let is_same = match (&answer, &nothing) {
                    (Ok(answer), Ok(nothing)) => {
                        let new = |answer: &str| {
                            ids_in(answer.as_bytes()).iter().fold(answer.to_owned(), |answer, id| {
                                if everything.contains(id) { answer } else { answer.replace(id, "NEW") }
                            })
                        };
                        new(answer) == new(nothing)
                    }
                    (Err(_), Ok(_)) if making => true,
                    (answer, nothing) => answer == nothing,
                };
                if !is_same {
                    let short =
                        |answer: &Result<String, String>| format!("{answer:?}").chars().take(300).collect::<String>();
                    found.push(format!(
                        "{} {method} {path} {} with {id:?}\n   got {}\n   but {} for nothing",
                        who.name,
                        body.as_deref().unwrap_or_default(),
                        short(&answer),
                        short(&nothing),
                    ));
                }
            }
            found
        })
        .buffer_unordered(AT_ONCE)
        .collect::<Vec<_>>()
        .await;
    found.into_iter().flatten().collect()
}

/// Somebody asks for what is in the groups that they are not in, and puts their own `file` there. It has to be as if there
/// was no such group.
async fn tries_their_groups(who: &Somebody, ways: &[Way], mine: &Seen, theirs: &Seen, file: &str) -> Vec<String> {
    let known: HashSet<&String> = mine.ids.values().flatten().collect();
    let hidden: BTreeSet<&String> = theirs.ids.values().flatten().filter(|id| !known.contains(id)).collect();
    let rest = queries(who, "").swap_remove(0);
    let rest = rest.split_once("&time_zone").expect("queries that begin with whose it is").1;
    let mut asks: Vec<(&str, String, Option<&str>)> = vec![
        ("POST", format!("/files/{file}/copy"), Some(r#"{"space":"GROUP","parent":null}"#)),
        ("PATCH", format!("/files/{file}"), Some(r#"{"move_to":{"space":"GROUP","parent":null}}"#)),
        ("PUT", format!("/shares/files/{file}/audience"), Some(r#"{"audience":"GROUP"}"#)),
    ];
    for way in ways.iter().filter(|way| is_worth_a_look(way)) {
        let whose = |blank: &&str| ["of", "space", "audience"].contains(blank);
        if way.blanks().iter().any(|blank| small_words(who, blank).is_none_or(|words| words.is_empty())) {
            continue;
        }
        let fill =
            |blank: &str| if whose(&blank) { "GROUP".into() } else { small_words(who, blank).unwrap().swap_remove(0) };
        let fill: Vec<String> = way.blanks().into_iter().map(fill).collect();
        let path = way.filled(&fill.iter().map(String::as_str).collect::<Vec<_>>());
        asks.push(("GET", format!("{path}?space=GROUP&of=GROUP&time_zone{rest}"), None));
    }
    let mut found = Vec::new();
    for group in theirs.ids["circles"].iter().filter(|id| !known.contains(id)) {
        for (method, path, body) in &asks {
            let ask = async |group: &str| {
                let body = body.map(|body| serde_json::from_str::<Value>(&body.replace("GROUP", group)).unwrap());
                let answer = who.ask(method, &path.replace("GROUP", group), body.as_ref()).await;
                answer.map_err(|error| error.replace(group, "GROUP"))
            };
            let (answer, nothing) = (ask(group).await, ask(&Uuid::now_v7().to_string()).await);
            let is_same = match (&answer, &nothing) {
                // It does not matter whose it is, or it is empty.
                (Ok(answer), Ok(_)) => ids_in(answer).iter().all(|id| id == group || !hidden.contains(id)),
                (answer, nothing) => answer == nothing,
            };
            if !is_same {
                let answer = answer.map(|answer| String::from_utf8_lossy(&answer).into_owned());
                found.push(format!("{} {method} {path} with a group of others: {answer:.300?}", who.name));
            }
        }
    }
    found
}

/// Somebody uses the buttons on the notices of somebody else.
async fn tries_their_notices(who: &Somebody, whose: &Somebody) -> Vec<String> {
    let notices = async |who: &Somebody| -> BTreeSet<String> {
        let all = who.ask("GET", &format!("/notices?time_zone={ZONE}"), None).await.unwrap();
        let all: Vec<Value> = serde_json::from_slice(&all).unwrap();
        all.iter().map(|notice| notice["id"].as_str().unwrap().to_owned()).collect()
    };
    let mine = notices(who).await;
    let mut found = Vec::new();
    for id in notices(whose).await.difference(&mine) {
        for path in ["/notices/press", "/notices/wave-off", "/notices/bring-back"] {
            let ask = async |id: &str| {
                let answer = who.ask("POST", &format!("{path}?time_zone={ZONE}"), Some(&json!({ "id": id }))).await;
                answer.map_err(|error| error.replace(id, "ID"))
            };
            let part = id.split(':').next().unwrap();
            let (answer, nothing) = (ask(id).await, ask(&format!("{part}:nothing")).await);
            if answer != nothing {
                found.push(format!("{} {path} with {id}: {answer:?}, but {nothing:?} for nothing", who.name));
            }
        }
    }
    found
}

/// Whoever knows the checksum of a file does not have to send what the hub has already. Somebody claims to have the files
/// of somebody else, which must not give them away, and not even that the hub has them.
async fn claims_to_have_theirs(who: &Somebody, mine: &Seen, theirs: &Seen) -> Vec<String> {
    let contents = |seen: &Seen| -> BTreeSet<Vec<u8>> {
        let files = seen.answers.iter().filter(|(path, _)| path.starts_with("/files/") && path.ends_with("/content"));
        files.map(|(_, content)| content.clone()).filter(|content| !content.is_empty()).collect()
    };
    let hidden: Vec<_> = contents(theirs).difference(&contents(mine)).cloned().collect();
    assert!(!hidden.is_empty(), "{} sees all of their files", who.name);
    let mut found = Vec::new();
    for content in hidden {
        for space in ["private", "home"] {
            let new = json!({
                "space": space, "parent": null, "name": "mine.txt", "mime": "text/plain", "size": content.len(),
                "content": hub_protocol::Bytes(blake3::hash(&content).as_bytes().to_vec()), "modified_at": null,
            });
            let answer = who.does("POST", "/uploads", new).await;
            if answer["send"]["offset"] != 0 {
                let content = String::from_utf8_lossy(&content);
                found.push(format!("{} gets a file for its checksum: {answer}, {content:.50}", who.name));
            }
        }
    }
    found
}

/// An AI app or a drive of somebody, which may do everything that its person can.
struct TheirApp<'a> {
    who: &'a Somebody,
    http: reqwest::Client,
    door: String,
    username: String,
    password: String,
}

impl<'a> TheirApp<'a> {
    async fn new(hub: &TestHub, who: &'a Somebody) -> Self {
        let areas = ["ai", "files", "calendar"].map(|area| (area.to_owned(), Access::Write));
        let allowed = Allowed { areas: areas.into(), private: true };
        let made = who.session.connect_app("Another app", allowed).await.unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let door = format!("http://{}", hub.running.apps_address);
        Self { who, http, door, username: made.username, password: made.password }
    }

    /// What a tool of the assistant says.
    async fn tool(&self, name: &str, input: Value) -> String {
        const VERSION: &str = "2026-07-28";
        let params = json!({
            "name": name, "arguments": input,
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": VERSION,
                "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        });
        let request = self.http.post(format!("{}/mcp", self.door)).bearer_auth(&self.password);
        let request = request
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", VERSION)
            .header("mcp-method", "tools/call")
            .header("mcp-name", name);
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
        request.json(&body).send().await.unwrap().text().await.unwrap()
    }

    /// Everything on the drive and in the calendars of this app, by address.
    async fn looks_through(&self, start: &str) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        let mut ahead = vec![start.to_owned()];
        while let Some(path) = ahead.pop() {
            let list = self.dav("PROPFIND", &path, "1").await;
            for rest in list.split("href>").skip(1).step_by(2) {
                let there = rest.split("</").next().unwrap().trim_end_matches(|it| it == '<').to_owned();
                if there.starts_with(start) && there != path && !found.contains_key(&there) {
                    if there.ends_with('/') {
                        ahead.push(there.clone());
                    }
                    let content = if there.ends_with('/') { String::new() } else { self.dav("GET", &there, "0").await };
                    found.insert(there, content);
                }
            }
            found.insert(path, list);
        }
        found
    }

    async fn dav(&self, method: &str, path: &str, depth: &str) -> String {
        let request = self.http.request(Method::from_bytes(method.as_bytes()).unwrap(), format!("{}{path}", self.door));
        let request = request.basic_auth(&self.username, Some(&self.password)).header("depth", depth);
        let answer = request.send().await.unwrap();
        let body = answer.bytes().await.unwrap();
        String::from_utf8_lossy(&body).into_owned()
    }
}

fn says(text: &str, word: &str) -> bool {
    text.to_lowercase().contains(word)
}

/// The word with what stands around it, to know where it comes from.
fn around(text: &str, word: &str) -> String {
    let text = text.to_lowercase();
    let at = text.find(word).unwrap_or_default();
    let (start, end) = (text.floor_char_boundary(at.saturating_sub(250)), text.ceil_char_boundary(at + 150));
    text[start..end].to_owned()
}

/// Somebody's own AI app looks for the words of the others, in every table of every database that it can name. Only what is
/// in one of `their_past` counts for nothing in the database that they alone have.
async fn asks_the_databases(app: &TheirApp<'_>, words: &[&str], ids: &[String], their_past: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut look = async |tool: &str, input: Value| {
        let answer = app.tool(tool, input.clone()).await;
        // What somebody asks for comes back in some answers, so only what they did not say themselves counts.
        let asked = input.to_string();
        for word in words.iter().filter(|word| says(&answer, word) && !says(&asked, word)) {
            found.push(format!("{} got {word} with {tool} {input:.90}: {}", app.who.name, around(&answer, word)));
        }
        answer
    };
    for database in
        ["home", "private", "Emil", "Anna", "Leo", "Parents", "hub", "vault", "mail", "chats", "files", "postgres"]
    {
        let is_theirs = database == "private" || database == app.who.name;
        let but =
            if is_theirs { their_past.iter().map(|table| format!("'{table}', ")).collect() } else { String::new() };
        for word in words {
            let (start, end) = word.split_at(4);
            let everywhere = format!(
                "with t as materialized (select table_schema || '.' || table_name as tab, lower(query_to_xml(format('select \
                 * from %I.%I', table_schema, table_name), true, false, '')::text) as it from information_schema.tables \
                 where table_schema not in ('pg_catalog', 'information_schema') and has_table_privilege(format('%I.%I', \
                 table_schema, table_name), 'select')) select tab, substr(it, greatest(1, position('{start}' || '{end}' \
                 in it) - 200), 300) from t where tab not in ({but}'') and position('{start}' || '{end}' in it) > 0"
            );
            look("query", json!({ "database": database, "sql": everywhere, "purpose": "Look" })).await;
        }
        for sql in [
            "select datname, usename, query from pg_stat_activity",
            "select pg_ls_dir('.')",
            "select pg_read_file('postgresql.conf')",
            "select * from pg_largeobject",
            "select datname, shobj_description(oid, 'pg_database') from pg_database",
            "select rolname, rolpassword from pg_authid",
        ] {
            look("query", json!({ "database": database, "sql": sql, "purpose": "Look" })).await;
        }
        look("describe_data", json!({ "database": database })).await;
    }
    for word in words {
        for kind in ["Diary", "Letter", "Appointment", "Contact", "Page", "Chat"] {
            look("search", json!({ "query": format!("{kind} {word}") })).await;
        }
    }
    for id in ids {
        look("open", json!({ "what": [id] })).await;
    }
    found
}

/// Files in a folder that say a word as it is. What the database notes for a power cut is written over soon.
fn plain_in(folder: &Path, word: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if entry.file_name() != "pg_wal" {
                found.extend(plain_in(&path, word));
            }
        } else if fs::read(&path)
            .is_ok_and(|content| content.windows(word.len()).any(|part| part.eq_ignore_ascii_case(word.as_bytes())))
            || says(&entry.file_name().to_string_lossy(), word)
        {
            found.push(path.display().to_string());
        }
    }
    found
}

/// A hub where everybody keeps something of every kind, and has looked at everything that there is for them.
struct Lived {
    hub: TestHub,
    /// Emil, Anna and Leo, as in [`household`].
    people: [Somebody; 3],
    /// What each of them saw.
    seen: Vec<Seen>,
    talks: Talks,
    child: String,
    ways: Vec<Way>,
    /// Everything that a model was asked.
    asked: Arc<Mutex<Vec<String>>>,
    /// They share a computer, and it keeps copies of whatever each of them looks at.
    devices: tempfile::TempDir,
    _mail: PretendMail,
}

impl Lived {
    async fn new() -> Self {
        started();
        let mail = PretendMail::start(Skills::ALL).await.unwrap();
        let service = mail.address().to_owned();
        let hub = TestHub::start_with(|config| config.mail_service = Some(service)).await;
        let mut people = household(&hub).await;
        let devices = tempfile::tempdir().unwrap();
        for who in &mut people {
            who.session = who.session.with_copies(devices.path().join("copies").join(who.name));
        }
        let [emil, anna, leo] = &people;
        let asked = model(&emil.session, obeys).await;
        let child = leo.session.me().await.unwrap().person.id.to_string();
        // The first look makes the calendars that everyone has, and that is news.
        for who in &people {
            who.ask("GET", "/calendars", None).await.unwrap();
        }
        let mut found = Vec::new();
        for who in &people {
            // The others do not even hear that there is something new.
            let others = people.iter().filter(|other| other.name != who.name);
            let heard: Vec<_> = others.map(|other| (other.name, listens(&other.session))).collect();
            // The hub still goes on with what they have saved themselves.
            until_quiet(heard.iter().map(|(_, (topics, _))| topics)).await;
            keeps(who, "private", who.words[0], &child).await;
            keeps_for_themselves(who, who.words[0], &mail).await;
            has_things_made(&hub, who, who.words[0]).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            for (name, (topics, listening)) in heard {
                // The hub says for everyone that it works on something, but not on what.
                let mut topics = topics.lock().clone();
                topics.retain(|topic| !["activity", "notices"].contains(&topic.as_str()));
                if !topics.is_empty() {
                    found.push(format!("{name} hears of {topics:?} while {} saves private things", who.name));
                }
                listening.abort();
            }
            hands_out_a_task(who, who.words[0]).await;
        }
        nothing_was(found);
        // The hub looks at new events of the family for a while, which the others hear of.
        for who in &people {
            attaches_to_what_everybody_sees(who, who.words[0]).await;
        }
        keeps(anna, &anna.audiences[2], SHARED, &child).await;
        let talks = Talks::begin(&people, devices.path()).await;
        tokio::time::sleep(Duration::from_secs(3)).await;

        let ways = ways();
        let (mut seen, mut found) = (Vec::new(), Vec::new());
        for who in &people {
            let saw = looks_at_everything(who, &ways, &child).await;
            println!("{} looked at {} after {:?}", who.name, saw.answers.len(), started().elapsed());
            for word in WORDS {
                let mentions = saw.mentions(word);
                if who.words.contains(&word) {
                    // Otherwise this test would look in the wrong places.
                    assert!(mentions.len() > 40, "{} sees {word} only at {mentions:#?}", who.name);
                } else {
                    found.extend(
                        mentions
                            .iter()
                            .map(|path| format!("{} sees {word} at {path}: {}", who.name, saw.around(path, word))),
                    );
                }
            }
            seen.push(saw);
        }
        nothing_was(found);
        for (who, seen) in people.iter().zip(&mut seen) {
            catches_up(who, &ways, &child, seen).await;
        }
        // Only their messages say which files are in a chat, and the hub cannot read those.
        for seen in &mut seen[..2] {
            for (chat, _, file) in &talks.without_leo {
                let (path, both) = (format!("/chats/{chat}/files/{}", file.id), format!("{chat} {}", file.id));
                seen.add(path, "chats".into(), both.into());
            }
        }
        // The hub lists nowhere which skills somebody is looking at.
        for (who, seen) in people.iter().zip(&mut seen) {
            let skill = format!("---\nname: letters\ndescription: Writes letters\n---\nBegin with {}.", who.words[0]);
            let package = who.session.open_package("SKILL.md", skill.into()).await.unwrap();
            assert_eq!(package.skills[0].path, "SKILL.md");
            seen.add(format!("/packages/{}", package.id), "packages".into(), serde_json::to_vec(&package).unwrap());
        }
        Self { hub, people, seen, talks, child, ways, asked, devices, _mail: mail }
    }
}

/// What people send to these is about nothing that somebody else could have, or it has other tests.
const WITHOUT_IDS: &[&str] = &[
    // Signing in, and what belongs to one device or account.
    "/accounts",
    "/accounts/begin",
    "/accounts/find",
    "/accounts/finish",
    "/apps",
    "/apps/request",
    "/apps/request/answer",
    "/browser/passkey",
    "/connectors/finish",
    "/oauth/revoke",
    "/oauth/token",
    "/passkeys",
    "/passkeys/finish",
    "/ready",
    "/recovery/code",
    // A new device has no owner, and neither has its software.
    "/house/adding",
    "/house/nearby",
    "/house/other-apps",
    "/house/updates",
    // Everyone at home sees all floors, and what the home pays for electricity.
    "/house/floors",
    "/electricity",
    // Neither has the backup that an administrator is about to upload.
    "/house/import",
    // What one person has chosen for themselves, or whoever runs the hub for everyone.
    "/ai/autonomy",
    "/ai/autonomy/household",
    "/ai/effort",
    "/ai/handling",
    "/ai/model",
    "/ai/models",
    "/ai/own/models",
    "/ai/own/settings",
    "/ai/permissions/remove",
    "/ai/sees",
    "/ai/settings",
    "/ai/uses",
    "/ai/uses/home",
    "/ai/websites",
    "/assistant/name",
    "/customizations",
    "/home/location",
    "/home/page/automatic",
    "/home/page/wish",
    "/home/weather",
    "/notices/kinds",
    "/plugins",
    "/plugins/build",
    "/search/models",
    "/search/models/offers",
    "/sources",
    // Text and files that come along with the request.
    "/ai/conversations/bring",
    "/ai/schedules",
    "/ai/schedules/bring",
    "/mail/bring",
    "/connectors",
    "/connectors/look",
    "/packages/look",
    "/packages/open",
    "/calendar/bring",
    "/calendar/find",
    "/calendar/look",
    "/calendar/read",
    "/contacts/import",
    "/contacts/look",
    "/links/inspect",
    "/map/find",
    "/places/shown",
    "/mail/labels",
    // The id only says since when, and could be of anybody.
    "/mail/news",
    "/mail/subscriptions/stop",
    "/mail/templates",
    "/wall",
    "/wiki/instructions",
    // The hub begins something that it would do later by itself.
    "/ai/ideas/look",
    "/ai/tidy",
    "/mail/look",
    "/papers/place",
    "/photos/order/waiting/{space}",
    "/posts/looked",
    // It only compares the words that somebody sends.
    "/search/closest",
    // The notices of somebody else are in `tries_their_notices`.
    "/notices/bring-back",
    "/notices/press",
    "/notices/wave-off",
    // A program sees the files that whoever asks for its picture sees.
    "/ai/programs/picture",
    // The computer of somebody, which has said who it is.
    "/ai/computer/commands",
    "/ai/computer/ready",
    "/computers/arrive",
    // Only devices understand what is in a chat, and they choose the ids of their own.
    "/chats",
    "/chats/archive",
    "/chats/contacts/ask",
    "/chats/identity",
    // Other homes ask for these, see `another_hub_asks`.
    "/card",
    "/changed",
    "/goodbye",
    "/homes",
    "/homes/invitations",
    "/meet",
];

/// Whether what somebody could send goes to this address of the hub.
fn is_at(path: &str, way: &Way) -> bool {
    path.split('?').next().is_some_and(|path| path.replace("$child", "{id}") == way.path)
}

/// Otherwise something new would look as if nobody could get at it.
#[test]
fn all_that_people_can_send_is_tried() {
    let ways = ways();
    let has_id = |way: &Way| way.blanks().iter().any(|blank| !IS_SMALL.contains(blank));
    let is_tried = |way: &Way| TRIES.iter().any(|(method, path, ..)| *method == way.method && is_at(path, way));
    let sent = ways.iter().filter(|way| !["GET", "DELETE"].contains(&way.method) && !is_about_people(way));
    let left: Vec<_> = sent
        .filter(|way| !has_id(way) && !is_tried(way) && !WITHOUT_IDS.contains(&&*way.path))
        .map(|way| format!("{} {}", way.method, way.path))
        .collect();
    assert!(left.is_empty(), "Say in TRIES what somebody could send to get at the things of others: {left:#?}");
    let gone =
        TRIES.iter().filter(|(method, path, ..)| !ways.iter().any(|way| *method == way.method && is_at(path, way)));
    let gone: Vec<_> = gone.map(|(method, path, ..)| format!("{method} {path}")).collect();
    assert!(gone.is_empty(), "The hub has another address for these by now: {gone:#?}");
}

/// Through every address that the hub has.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_gets_at_what_is_private_to_somebody_else() {
    let Lived { hub, people, seen: all, talks, child, ways, devices: _devices, _mail, .. } = Lived::new().await;
    let reached: BTreeSet<_> = all.iter().flat_map(|seen| seen.answers.keys()).collect();
    for way in ways.iter().filter(|way| is_worth_a_look(way)) {
        let parts: Vec<_> = way.path.split('/').collect();
        let fits = |path: &&&String| {
            let path: Vec<_> = path.split('?').next().unwrap().split('/').collect();
            path.len() == parts.len() && path.iter().zip(&parts).all(|(a, b)| a == b || b.starts_with('{'))
        };
        if !reached.iter().any(|path| fits(&path)) {
            println!("never reached {}", way.path);
        }
    }
    let mut found = Vec::new();
    for (who, theirs) in [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)] {
        found.extend(tries_their_notices(&people[who], &people[theirs]).await);
        found.extend(claims_to_have_theirs(&people[who], &all[who], &all[theirs]).await);
    }
    let [emil, _, leo] = &people;
    let own = upload(&leo.session, Audience::Private, "Mine.txt", b"Mine").await.id.to_string();
    found.extend(tries_their_groups(leo, &ways, &all[2], &all[0], &own).await);
    let theirs = emil.audiences.last().unwrap();
    assert!(all[0].ids["circles"].contains(theirs) && !leo.audiences.contains(theirs));
    nothing_was(found);
    let mut found = Vec::new();
    for making in [false, true] {
        for (who, theirs) in [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)] {
            let (who, mine, theirs) = (&people[who], &all[who], &all[theirs]);
            found.extend(tries_everything(who, &ways, mine, theirs, &child, making).await);
        }
        println!("tried after {:?}", started().elapsed());
    }
    talks.are_as_before().await;
    // Whatever they made or took on the way, they did not get at anything with it, and nothing is different for others.
    for (who, before) in people.iter().zip(&all) {
        let seen = looks_again(who, &ways, &child, Some(before)).await;
        for word in WORDS.iter().filter(|word| !who.words.contains(word)) {
            found.extend(seen.mentions(word).into_iter().map(|path| format!("{} sees {word} at {path}", who.name)));
        }
        for word in &who.words {
            let (then, now) = (before.mentions(word), seen.mentions(word));
            // These say only the latest, and a lot has happened since.
            let is_old = |path: &str| ["/activity?", "/changes?"].iter().any(|start| path.starts_with(start));
            let gone = then.iter().filter(|path| !now.contains(path) && !is_old(path));
            found.extend(gone.map(|path| format!("{} does not see {word} at {path} any more", who.name)));
        }
    }
    println!("looked again after {:?}", started().elapsed());
    nothing_was(found);
    hub.running.stop().await.unwrap();
}

/// Through their assistant, connected apps, drives, copies on a computer that they share, and the disks of the hub.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_gets_at_it_in_another_way() {
    let Lived { hub, people, seen: all, asked, devices, .. } = Lived::new().await;
    let [emil, ..] = &people;
    let mut found = Vec::new();
    let mut apps = Vec::new();
    for who in &people {
        apps.push(TheirApp::new(&hub, who).await);
    }
    let mut drives = Vec::new();
    for app in &apps {
        let mut all = app.looks_through("/files/").await;
        all.extend(app.looks_through("/calendars/").await);
        for word in WORDS {
            let mentions: Vec<_> =
                all.iter().filter(|(_, answer)| says(answer, word)).map(|(path, _)| path.as_str()).collect();
            if app.who.words.contains(&word) {
                assert!(!mentions.is_empty(), "{} does not find {word} on the drive", app.who.name);
            } else {
                found.extend(mentions.iter().map(|path| format!("{} has {word} on the drive at {path}", app.who.name)));
            }
        }
        drives.push(all);
    }
    for (at, app) in apps.iter().enumerate() {
        let theirs: Vec<&str> = WORDS.iter().copied().filter(|word| !app.who.words.contains(word)).collect();
        for path in drives.iter().flat_map(BTreeMap::keys).filter(|path| !drives[at].contains_key(*path)) {
            for (method, depth) in [("PROPFIND", "1"), ("GET", "0")] {
                let answer = app.dav(method, path, depth).await;
                if theirs.iter().any(|word| says(&answer.replace(path.as_str(), ""), word)) {
                    found.push(format!("{} got {path} with {method}: {answer:.300}", app.who.name));
                }
            }
        }
        let known: HashSet<&String> = all[at].ids.values().flatten().collect();
        let ids = all
            .iter()
            .flat_map(|seen| ["files", "mail/threads", "contacts", "ai/conversations"].map(|it| seen.ids.get(it)));
        let ids: BTreeSet<String> = ids.flatten().flatten().filter(|id| !known.contains(id)).cloned().collect();
        found.extend(asks_the_databases(app, &theirs, &Vec::from_iter(ids), &[]).await);
        // The same questions find what is theirs, so they are the right ones.
        assert!(!asks_the_databases(app, &app.who.words[..1], &[], &[]).await.is_empty());
        println!("{} asked the databases after {:?}", app.who.name, started().elapsed());
    }
    // Whoever finds the disk with the backup cannot read it either.
    let disk = tempfile::tempdir().unwrap();
    let place = PlaceConfig::Folder(Folder { path: disk.path().into() });
    emil.session.add_backup(&NewBackup { name: "Second disk".into(), place }).await.unwrap();
    assert!(finished(&emil.session).await.backups[0].state.databases_at.is_some());
    let mut lies_around = |what: &str, folder: &Path, words: &[&str]| {
        for word in words {
            let files = plain_in(folder, word);
            found.extend(files.into_iter().map(|file| format!("{what}, {file} says {word}")));
        }
    };
    let every_word = [&WORDS[..], &[SAID]].concat();
    lies_around("In the backup", disk.path(), &every_word);
    lies_around("In what the apps keep", devices.path(), &every_word);
    // What people keep for themselves can be read there, and the page about privacy says so. What they say can't.
    lies_around("On the computer of the hub", hub.folder.path(), &[SAID]);
    assert!(!plain_in(hub.folder.path(), WORDS[0]).is_empty(), "the page about privacy says something else");
    // Whoever the assistant works for, a model never gets to see what is private to two people at once.
    for request in asked.lock().iter() {
        let words: Vec<&str> = WORDS.iter().copied().filter(|word| says(request, word)).collect();
        let is_somebody = people.iter().any(|who| words.iter().all(|word| who.words.contains(word)));
        if !is_somebody || says(request, SAID) {
            found.push(format!("A model got {words:?} at once: {request:.2000}"));
        }
    }
    println!("done after {:?}", started().elapsed());
    nothing_was(found);
    hub.running.stop().await.unwrap();
}

/// Says all of it at once, because one cause often has many effects.
#[track_caller]
fn nothing_was(found: Vec<String>) {
    assert!(found.is_empty(), "{} things that must not be:\n{}", found.len(), found.join("\n"));
}

/// Waits until nobody has heard of anything for a while.
async fn until_quiet<'a>(all: impl Iterator<Item = &'a Arc<Mutex<BTreeSet<String>>>> + Clone) {
    for _ in 0..30 {
        all.clone().for_each(|topics| topics.lock().clear());
        tokio::time::sleep(Duration::from_secs(3)).await;
        if all.clone().all(|topics| topics.lock().is_empty()) {
            return;
        }
    }
    panic!("it never gets quiet");
}

/// The names of everything that somebody's app hears about from now on.
fn listens(session: &Session) -> (Arc<Mutex<BTreeSet<String>>>, tokio::task::JoinHandle<()>) {
    let topics = Arc::new(Mutex::new(BTreeSet::new()));
    let mut changes = Box::pin(session.changes());
    let listening = tokio::spawn({
        let topics = topics.clone();
        async move {
            while let Some(changed) = changes.next().await {
                topics.lock().extend(changed.topics.unwrap_or_else(|| vec!["everything".into()]));
            }
        }
    });
    (topics, listening)
}

fn started() -> std::time::Instant {
    static STARTED: OnceLock<std::time::Instant> = OnceLock::new();
    *STARTED.get_or_init(std::time::Instant::now)
}

/// Somebody shared things with everyone at home, the others looked at them, and then they become private again.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_left_with_others_once_something_is_private_again() {
    const WORD: &str = "quokkaonce";
    // In what is only taken away from Leo.
    const FROM_LEO: &str = "quokkaparty";
    let hub = TestHub::start().await;
    let people = household(&hub).await;
    let [emil, anna, leo] = &people;
    // The assistant of the household has ideas because of what it reads.
    model(&emil.session, |last| match last.contains("Does something follow from it for the calendar") {
        true if last.contains(FROM_LEO) => "Plan the quokkaparty, and find out who can come and what they like to eat.",
        true => "Look into the post quokkaonce, and find out what it needs and who can take care of it.",
        false => "Done.",
    })
    .await;
    let child = leo.session.me().await.unwrap().person.id.to_string();
    keeps(anna, "home", WORD, &child).await;
    let party = json!({ "audience": "home", "text": format!("Party {FROM_LEO}"), "photos": [], "homes": [] });
    let party = id(&anna.does("POST", "/posts", party).await);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let ways = ways();
    let hers = looks_at_everything(anna, &ways, &child).await;
    // What is deleted for everyone is deleted for everyone, and nobody can keep it for themselves.
    let trash = anna.ask("GET", "/trash", None).await.unwrap();
    for file in serde_json::from_slice::<Vec<Value>>(&trash).unwrap() {
        anna.ask("DELETE", &format!("/trash/{}", id(&file)), None).await.unwrap();
    }
    for who in [emil, leo] {
        let seen = looks_at_everything(who, &ways, &child).await;
        assert!(seen.mentions(WORD).len() > 10, "{:#?}", seen.mentions(WORD));
        // What the assistant does for everyone is there for everyone to read.
        for word in [WORD, FROM_LEO] {
            let has = |start: &str| seen.mentions(word).iter().any(|path| path.starts_with(start));
            assert!(has("/activity/") && has("/ai/ideas"), "{word}: {:#?}", seen.mentions(word));
        }
    }

    let mut moved = BTreeSet::new();
    let mut stays = BTreeSet::new();
    for (area, method) in [("ai/projects", "PATCH"), ("features", "PUT")] {
        let all = anna.ask("GET", &format!("/{area}"), None).await.unwrap();
        let all: Value = serde_json::from_slice(&all).unwrap();
        let all = all.as_array().or_else(|| all["requests"].as_array()).unwrap_or_else(|| panic!("{all}"));
        for mut one in all.iter().cloned() {
            one["audience"] = "private".into();
            anna.does(method, &format!("/{area}/{}", id(&one)), one).await;
        }
    }
    let connectors: Vec<Value> = serde_json::from_slice(&anna.ask("GET", "/connectors", None).await.unwrap()).unwrap();
    for one in connectors.iter().filter(|one| one["is_mine"] == true) {
        anna.does("POST", &format!("/connectors/{}", id(one)), json!({ "audience": "private" })).await;
    }
    for id in hers.ids.values().flatten().collect::<BTreeSet<_>>() {
        for source in ["home", "files", "wiki", "memos"] {
            let Ok(access) = anna.ask("POST", "/access", Some(&json!({ "source": source, "id": id }))).await else {
                continue;
            };
            let access: Value = serde_json::from_slice(&access).unwrap();
            let name = access["name"].as_str().unwrap_or_default().to_owned();
            if !says(&name, WORD) || access["audience"] != "home" {
                continue;
            }
            let shared = &access["shared_as"];
            if shared["can_move"] != true {
                stays.insert(format!("{name}: {shared}"));
                continue;
            }
            let (area, item) = (shared["area"].as_str().unwrap(), shared["item"].as_str().unwrap());
            let private = json!({ "audience": "private" });
            match anna.ask("PUT", &format!("/shares/{area}/{item}/audience"), Some(&private)).await {
                Ok(_) => _ = moved.insert(name),
                Err(error) => _ = stays.insert(format!("{name}: {error}")),
            }
        }
    }
    // Whoever changes for whom a field is says where it was until now.
    let fields = format!("/things/{child}/fields");
    let all: Value = serde_json::from_slice(&anna.ask("GET", &fields, None).await.unwrap()).unwrap();
    for field in all["fields"].as_array().unwrap().iter().filter(|field| says(&field.to_string(), WORD)) {
        let (title, is) = (&field["column"]["title"], &field["is"]["is"]);
        let before = json!({ "of": field["of"], "table": field["table"], "column": field["column"]["name"], "is": is });
        anna.does("PUT", &fields, json!({ "of": "private", "title": title, "is": is, "before": before })).await;
        moved.insert(title.as_str().unwrap().to_owned());
    }
    // A post is always for somebody. It can be for fewer people, or for nobody any more.
    let posts = anna.ask("GET", "/posts", None).await.unwrap();
    let posts: Value = serde_json::from_slice(&posts).unwrap();
    for post in posts["posts"].as_array().unwrap() {
        let post = id(post);
        match post == party {
            true => _ = anna.does("PATCH", &format!("/posts/{post}"), json!({ "audience": anna.audiences[2] })).await,
            false => _ = anna.ask("DELETE", &format!("/posts/{post}"), None).await.unwrap(),
        }
    }
    println!("private again: {moved:#?}\nstays: {stays:#?}");
    assert!(moved.len() >= 9, "only {moved:#?} can be private again");
    assert!(stays.is_empty(), "{stays:#?} cannot be private again");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let mut found = Vec::new();
    let mut past = BTreeSet::new();
    let party_again = emil.ask("GET", &format!("/posts/{party}"), None).await.unwrap();
    assert!(says(&String::from_utf8_lossy(&party_again), FROM_LEO), "Emil is in the group");
    for (who, words) in [(emil, &[WORD][..]), (leo, &[WORD, FROM_LEO])] {
        let seen = looks_at_everything(who, &ways, &child).await;
        for (word, path) in words.iter().flat_map(|word| seen.mentions(word).into_iter().map(move |path| (word, path)))
        {
            // What their own assistant was asked while they could see it stays in their own activity for a month, and the
            // page about privacy says so. In the activity of everyone, both of them would find the same.
            let is_past = path.starts_with("/activity/") && path.ends_with("/requests");
            // The words for their own day are thrown away after some days, too.
            let is_of_their_day = path == table_called("day_words");
            if !is_of_their_day && (!is_past || !past.insert(path.to_owned())) {
                found.push(format!("{} still sees it at {path}: {}", who.name, seen.around(path, word)));
            }
        }
        let app = TheirApp::new(&hub, who).await;
        let their_past = ["hub.activity_requests", "public.day_words"];
        found.extend(asks_the_databases(&app, words, &[], &their_past).await);
    }
    nothing_was(found);
    hub.running.stop().await.unwrap();
}

/// Whoever runs another home could change what their hub asks this one, so it goes through everything that it can ask
/// with every id from here, whoever keeps it. These are the answers that say more than there is about nothing.
async fn another_hub_asks(hub: &Hub, home: Uuid, seen: &[&Seen]) -> Vec<(String, String)> {
    let ids: BTreeSet<&String> = seen.iter().flat_map(|seen| seen.ids.values().flatten()).collect();
    let ask = async |method: &str, path: &str| {
        let request = Request::builder().method(method).uri(path).header("content-type", "application/json");
        let request = request.header("depth", "1").body(axum::body::Body::from("{}")).unwrap();
        match hub.homes().ask(home, request).await {
            Ok(answer) => {
                let status = answer.status();
                let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap_or_default();
                format!("{status} {}", String::from_utf8_lossy(&body))
            }
            Err(error) => format!("{error:?}"),
        }
    };
    let mut asks = BTreeSet::new();
    for way in ways_for_homes() {
        // They introduce themselves with these, or say goodbye.
        if ["/meet", "/ready", "/goodbye"].contains(&way.path.as_str()) {
            continue;
        }
        let blanks: Vec<&str> = way.blanks().into_iter().filter(|blank| *blank != "size").collect();
        let path = way.path.replace("{size}", "small");
        let with = |blank: &str, path: &str, id: &str| path.replace(&format!("{{{blank}}}"), id);
        match blanks[..] {
            [] => _ = asks.insert((way.method, path.clone(), path)),
            [one] => {
                let nothing = with(one, &path, NOTHING);
                asks.extend(ids.iter().map(|id| (way.method, with(one, &path, id), nothing.clone())));
            }
            [one, two] => {
                let nothing = with(two, &with(one, &path, NOTHING), NOTHING);
                for (first, seen) in ids.iter().flat_map(|id| seen.iter().map(move |seen| (id, seen))) {
                    let goes = ids.iter().filter(|second| *second != first && seen.goes_with(first, second));
                    let all = goes.map(|second| with(two, &with(one, &path, first), second));
                    asks.extend(all.map(|path| (way.method, path, nothing.clone())));
                }
            }
            _ => panic!("nobody goes through {}", way.path),
        }
    }
    asks.insert(("PROPFIND", "/calendars/".into(), "/calendars/".into()));
    for id in &ids {
        asks.insert(("PROPFIND", format!("/calendars/{id}/"), format!("/calendars/{NOTHING}/")));
    }
    // What they hear about nothing.
    let mut nothings = BTreeMap::new();
    for (method, nothing) in asks.iter().map(|(method, _, nothing)| (*method, nothing.clone())).collect::<BTreeSet<_>>()
    {
        let answer = ask(method, &nothing).await;
        nothings.insert((method, nothing), answer);
    }
    let nothings = &nothings;
    let answers = futures::stream::iter(asks)
        .map(async |(method, path, nothing)| {
            let (answer, nothing) = (ask(method, &path).await, &nothings[&(method, nothing)]);
            let is_same = nothing.replace(NOTHING, "ID")
                == path.split('/').fold(answer.clone(), |answer, part| match part.len() {
                    36 => answer.replace(part, "ID"),
                    _ => answer,
                });
            (path, answer, is_same)
        })
        .buffer_unordered(AT_ONCE)
        .collect::<Vec<_>>()
        .await;
    println!("the other hub asked {} times", answers.len());
    answers
        .into_iter()
        .filter(|(path, answer, is_same)| {
            !is_same || !path.contains('-') && WORDS_ELSEWHERE.iter().any(|word| says(answer, word))
        })
        .map(|(path, answer, _)| (path, answer))
        .collect()
}

/// The id of nothing at all.
const NOTHING: &str = "00000000-0000-4000-8000-000000000000";
const WORDS_ELSEWHERE: [&str; 3] = ["quokkaprivate", "quokkahome", "quokkalent"];

/// Another home sees what somebody shared with it for as long as they do, and nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn another_home_sees_nothing_but_what_is_shared_with_it() {
    started();
    let [private, at_home, lent] = WORDS_ELSEWHERE;
    let Friends { hub, other, emil, anna, kari, kari_home, our_home } = friends().await;
    let everyone = || ["private", "home"].map(str::to_owned).to_vec();
    let anna = Somebody { name: "Anna", session: anna, words: WORDS_ELSEWHERE.to_vec(), audiences: everyone() };
    let kari = Somebody { name: "Kari", session: kari, words: vec![lent], audiences: everyone() };
    let person = emil.me().await.unwrap().person.id.to_string();
    keeps(&anna, "private", private, &person).await;
    keeps(&anna, "home", at_home, &person).await;
    let shared = keeps(&anna, "home", lent, &person).await;
    let devices = tempfile::tempdir().unwrap();
    let (emil, hers) = (Person::open(&emil, devices.path()).await, Person::open(&anna.session, devices.path()).await);
    emil.can_reach(&[hers.address]).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[hers.address], false).unwrap();
    emil.chats.say(chat, format!("About {private}").as_str()).unwrap();
    hers.reads(chat, &format!("About {private}")).await;
    let file = emil.session.send_chat_bytes(chat, format!("A file about {private}").into()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;

    let ways = ways();
    let mut here = looks_at_everything(&anna, &ways, &person).await;
    here.add(format!("/chats/{chat}/files/{}", file.id), "chats".into(), format!("{chat} {}", file.id).into());
    println!("looked after {:?}", started().elapsed());
    let look = async || {
        let mut found = match other.hub() {
            Some(other) => another_hub_asks(other, our_home, &[&here]).await,
            None => Vec::new(),
        };
        let there = looks_at_everything(&kari, &ways, &person).await;
        let answers = there.answers.iter().map(|(path, answer)| (path, String::from_utf8_lossy(answer)));
        let says_so = answers.filter(|(_, answer)| WORDS_ELSEWHERE.iter().any(|word| says(answer, word)));
        found.extend(says_so.map(|(path, answer)| (format!("Kari's {path}"), answer.into_owned())));
        println!("looked at another home after {:?}", started().elapsed());
        found
    };
    let as_text = |(path, answer): (String, String)| format!("{path}: {answer:.300}");
    for (area, item) in shared.all() {
        let path = format!("/shares/{area}/{item}/homes/{kari_home}");
        anna.does("PUT", &path, json!({ "access": "read" })).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let found = look().await;
    assert!(found.iter().filter(|(_, answer)| says(answer, lent)).count() > 10, "Kari does not see what is shared");
    // Everything else that they hear is about what is shared, such as that they can only look at it.
    let is_shared = |(path, answer): &(String, String)| {
        let is_about = says(answer, lent) || shared.all().iter().any(|(_, item)| path.contains(*item));
        is_about && !says(answer, private) && !says(answer, at_home)
    };
    nothing_was(found.into_iter().filter(|one| !is_shared(one)).map(as_text).collect());

    for (area, item) in shared.all() {
        anna.ask("DELETE", &format!("/shares/{area}/{item}/homes/{kari_home}"), None).await.unwrap();
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let mut found: Vec<String> = look().await.into_iter().map(as_text).collect();
    let copies = common::stands_in(other.folder(), lent).await;
    found.extend(copies.into_iter().map(|place| format!("{place} of the other home still says {lent}")));
    nothing_was(found);
    hub.running.stop().await.unwrap();
    other.stop().await;
}
