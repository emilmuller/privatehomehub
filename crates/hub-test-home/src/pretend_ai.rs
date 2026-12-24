//! A model that only pretends. It lets the AI of the test home do real things, such as making a shopping list, without
//! an account anywhere. What it says is written down here and depends on words in the question.

use std::{
    convert::Infallible,
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use anyhow::Context;
use axum::{
    Json, Router,
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    routing::{get, post},
};
use futures::Stream;
use hub_client::{
    Session,
    protocol::{
        ai::{AiModel, AiProtocol, AiProvider, AiSettings, ConversationState, NewConversation},
        wiki::WikiOf,
    },
};
use serde_json::{Value, json};

use crate::{day, ideas, letters, mail, wiki, workshop};

/// Where the model of a hub is. Always the same for one hub, because it remembers where its AI is. And another one for
/// each hub, because two test homes that run side by side can be of different ages.
fn address(hub: SocketAddr) -> SocketAddr {
    ([127, 0, 0, 1], 40_196 + hub.port() % 10_000).into()
}

/// Of the model and of its provider.
pub const NAME: &str = "Pretend";

/// The provider that counts as one outside of the home.
const ELSEWHERE: &str = "Pretend elsewhere";

/// A model whose account is always empty, to see how others step in for it.
const BROKE: &str = "pretend-broke";

type Refusal = (StatusCode, Json<Value>);

/// One answer of the model.
#[derive(Default)]
pub struct Say {
    pub thinking: &'static str,
    pub text: &'static str,
    /// Said instead of `text`, if it depends on what was asked.
    pub made: String,
    pub calls: Vec<(&'static str, Value)>,
}

/// Runs for as long as the test home does.
pub async fn start(hub: SocketAddr) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(address(hub)).await.context("another test home runs already")?;
    let app = Router::new().route("/v1/chat/completions", post(answer)).route("/v1/models", get(models));
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(())
}

async fn models() -> Json<Value> {
    let model = |id: &str| json!({ "id": id });
    let models = ["pretend", "pretend-quick", BROKE].map(model);
    Json(json!({ "data": models }))
}

/// Makes the hub use it.
pub async fn connect(owner: &Session, hub: SocketAddr) -> anyhow::Result<()> {
    let ai = owner.ai();
    let provider = AiProvider {
        name: NAME.into(),
        protocol: AiProtocol::OpenAiChat,
        address: Some(format!("http://{}/v1", address(hub))),
        key: None,
        has_key: false,
    };
    let model = AiModel {
        name: NAME.into(),
        provider: NAME.into(),
        model: "pretend".into(),
        context_window: 200_000,
        max_output: 8_000,
        effort: Default::default(),
        web_search: false,
        price: None,
    };
    // A real one from last time stays, because only the hub still knows its key.
    let mut settings = ai.settings().await?;
    take_out(&mut settings);
    // This address leads here as well, but no home would have it. So it counts as one outside.
    let outside = AiProvider {
        name: ELSEWHERE.into(),
        address: provider.address.as_ref().map(|address| address.replace("127.0.0.1", "0.0.0.0")),
        ..provider.clone()
    };
    settings.providers.extend([provider, outside]);
    let quick = AiModel { name: format!("{NAME}, quick"), model: "pretend-quick".into(), ..model.clone() };
    let broke =
        AiModel { name: format!("{NAME}, broke"), provider: ELSEWHERE.into(), model: BROKE.into(), ..model.clone() };
    settings.models.splice(0..0, [model, quick, broke]);
    settings.standins = vec![format!("{NAME}, quick")];
    let small_model = Some(NAME.into());
    ai.change_settings(&AiSettings { small_model, ..settings }).await?;
    Ok(())
}

/// Whether the home has the pretend one, and not one that costs money.
pub async fn is_used(owner: &Session) -> anyhow::Result<bool> {
    Ok(owner.ai().settings().await?.providers.iter().any(|provider| provider.name == NAME))
}

/// Leaves only what is not pretended.
pub fn take_out(settings: &mut AiSettings) {
    settings.providers.retain(|provider| ![NAME, ELSEWHERE].contains(&provider.name.as_str()));
    settings.models.retain(|model| ![NAME, ELSEWHERE].contains(&model.provider.as_str()));
    let is_there = |name: &String| settings.models.iter().any(|model| model.name == *name);
    settings.small_model = settings.small_model.take().filter(is_there);
    settings.standins.retain(is_there);
}

/// Has a few conversations, so that there is something to look at.
pub async fn move_in(owner: &Session) -> anyhow::Result<()> {
    let ai = owner.ai();
    for question in [
        "What can you do for us?",
        "Can you keep an eye on a few things for me? I drink my coffee black, and please don't disturb me before 7. Emma is \
         allergic to nuts.",
        "Make a shopping list for us",
        "How much electricity do we use?",
        "When is Leo's dentist appointment?",
        "What should we do this weekend?",
        "Get the living room ready for a film",
        "The boiler hums. What should I check?",
        "How is the monthly payment of our loan worked out?",
        "Should we take the train or the ferry on our holiday?",
    ] {
        let id = ai.start(&NewConversation::default()).await?.id;
        ai.say(id, question).await?;
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let now = ai.conversation(id).await?;
            if now.conversation.state != ConversationState::Working && now.queued.is_empty() {
                break;
            }
        }
    }
    Ok(())
}

/// Waits until it has nothing left to do. Helpers go on after a conversation has answered, and the hub also asks for
/// chats and letters.
pub async fn rest(owner: &Session) -> anyhow::Result<()> {
    // Longer than the hub takes from one request to the next.
    const QUIET: Duration = Duration::from_secs(2);
    for _ in 0..60 {
        let before = Answer::begun();
        tokio::time::sleep(QUIET).await;
        let works = owner.ai().conversations().await?.iter().any(|talk| talk.state == ConversationState::Working);
        if !works && Answer::begun() == before && Answer::under_way() == 0 {
            return Ok(());
        }
    }
    anyhow::bail!("the pretend AI does not come to rest")
}

/// An answer that is being written.
struct Answer;

static BEGUN: AtomicUsize = AtomicUsize::new(0);
static ENDED: AtomicUsize = AtomicUsize::new(0);

impl Answer {
    fn begin() -> Self {
        BEGUN.fetch_add(1, Ordering::SeqCst);
        Self
    }

    fn begun() -> usize {
        BEGUN.load(Ordering::SeqCst)
    }

    fn under_way() -> usize {
        Self::begun() - ENDED.load(Ordering::SeqCst)
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        ENDED.fetch_add(1, Ordering::SeqCst);
    }
}

async fn answer(Json(request): Json<Value>) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, Refusal> {
    if request["model"] == BROKE {
        let error = json!({ "error": { "message": "Insufficient Balance", "code": "insufficient_quota" } });
        return Err((StatusCode::PAYMENT_REQUIRED, Json(error)));
    }
    let under_way = Answer::begin();
    let messages = request["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let mut say = decide(messages);
    if say.made.is_empty() {
        say.made = say.text.into();
    }
    let read = messages.iter().map(text).map(|text| text.len() / 4).sum::<usize>();
    let stream = async_stream::stream! {
        let _until_the_end = under_way;
        let chunk = |delta: Value| Ok(Event::default().data(json!({ "choices": [{ "delta": delta }] }).to_string()));
        for words in few_words(say.thinking) {
            yield chunk(json!({ "reasoning_content": words }));
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        for words in few_words(&say.made) {
            yield chunk(json!({ "content": words }));
            tokio::time::sleep(Duration::from_millis(70)).await;
        }
        for (index, (name, input)) in say.calls.iter().enumerate() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let id = format!("call_{}_{index}", jiff::Timestamp::now().as_nanosecond());
            let function = json!({ "name": name, "arguments": input.to_string() });
            yield chunk(json!({ "tool_calls": [{ "index": index, "id": id, "function": function }] }));
        }
        let written = (say.thinking.len() + say.made.len()) / 4 + say.calls.len() * 60;
        let end = json!({
            "choices": [{ "delta": {}, "finish_reason": "stop" }],
            "usage": {
                "prompt_tokens": read,
                "prompt_tokens_details": { "cached_tokens": read / 2 },
                "completion_tokens": written
            }
        });
        yield Ok(Event::default().data(end.to_string()));
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

fn few_words(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_inclusive(' ').collect();
    words.chunks(4).map(|words| words.concat()).collect()
}

fn text(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        parts => parts.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect(),
    }
}

fn decide(messages: &[Value]) -> Say {
    let is_person = |message: &&Value| {
        let text = text(message);
        let is_from_hub =
            ["[For you to know", "[The pictures from the results"].iter().any(|start| text.starts_with(start));
        message["role"] == "user" && !is_from_hub && !text.contains("The helper “")
    };
    let question = messages.iter().rfind(is_person).map(text).unwrap_or_default().to_lowercase();
    // How often the model has already been asked since the person wrote.
    let since = messages.iter().rposition(|message| is_person(&message)).unwrap_or_default();
    let turn = messages[since..].iter().filter(|message| message["role"] == "assistant").count();
    let about = |word: &str| question.contains(word);

    let is_told =
        |words: &str| messages.iter().any(|message| message["role"] != "user" && text(message).contains(words));
    // The hub shows a chat as lines that begin with the time, and the last one is what is new.
    let last = question.lines().rfind(|line| line.starts_with('[')).unwrap_or_default();
    if is_told("Decide whether the AI should say something now") {
        let is_for_me =
            ["dentist", "shopping list", "pack", "remind", "electricity"].iter().any(|word| last.contains(word));
        return Say { text: if is_for_me { "speak" } else { "quiet" }, ..Say::default() };
    }
    if is_told("Here you are a member of a chat") {
        return in_a_chat(last, turn);
    }
    if is_told("their home hub keeps what they will want to know again") {
        // The hub puts a number in front of every message.
        let said = question.lines().find(|line| line.contains("strawberries"));
        let number = said.and_then(|line| line.split(' ').next()?.parse::<u32>().ok());
        let made = number.map(|number| format!("{number}: Mia cannot have strawberries, she gets a rash"));
        return Say { made: made.unwrap_or_else(|| "none".into()), ..Say::default() };
    }
    if is_told("a sentence that somebody wants to keep of them for years") {
        return Say { text: "yes", ..Say::default() };
    }
    if is_told("You sort what is on a family's calendar") {
        return Say { made: day::natures(&question), ..Say::default() };
    }
    if is_told("You write the one line that greets somebody") {
        return Say { made: day::line(&messages.last().map(text).unwrap_or_default()), ..Say::default() };
    }
    if is_told("and you look after the wiki of a chat") {
        return Say { text: "The wiki is up to date.", ..Say::default() };
    }
    if is_told("and you look after the wiki of") {
        let of = if is_told("the wiki of a family") { WikiOf::Home } else { WikiOf::Mine };
        let results: Vec<String> =
            messages[since..].iter().filter(|message| message["role"] == "tool").map(text).collect();
        return wiki::keep(of, &question, &results.join("\n"), turn);
    }
    if is_told("Decide whether there is one thing it should get ready") {
        return ideas::noticed(&question);
    }
    if is_told("# Nobody has asked for this") {
        return ideas::look_into(&question, turn);
    }
    if is_told("They want it. You can do everything") {
        return ideas::wanted(turn);
    }
    if about("nobody is waiting for you now") {
        return Say { text: "Everything is in its place already.", ..Say::default() };
    }
    if about("call sort_letter now") {
        return Say { calls: vec![("sort_letter", letters::sorted(&question))], ..Say::default() };
    }
    if is_told("You sort the new mail of one person") {
        return Say { calls: vec![("sort_mail", mail::sorted(&question))], ..Say::default() };
    }
    if is_told("You write a mail for a person") {
        return Say { calls: vec![("write_mail", mail::written(&question))], ..Say::default() };
    }
    if about("write its title") {
        let text = match () {
            () if about("can you do") => "What the AI can do",
            () if about("this weekend") => "Ideas for the weekend",
            () if about("birthday page") || about("pocket money") => workshop::title(&question),
            () if about("birthday") => "Planning a birthday",
            () if about("shopping") => "A shopping list for everybody",
            () if about("pack") => "What to pack",
            () if about("electricity") => "Our electricity",
            () if about("boiler") => "The boiler that hums",
            () if about("film") => "Ready for a film",
            () if about("loan") => "What the loan costs",
            () if about("holiday") => "Train or ferry",
            () if about("warranty") => "The dishwasher's warranty",
            () if about("photos") => "Photos of us",
            () if about("dentist") => "Leo's dentist appointment",
            () if about("keep an eye") => "Things to keep an eye on",
            () if about("folder") => "Notes from the folder",
            () => "A little chat",
        };
        return Say { text, ..Say::default() };
    }
    if is_told("in one folder on their own computer")
        && let Some(say) = workshop::turn(&question, turn)
    {
        return say;
    }
    if about("shopping") {
        return shopping().turn(turn);
    }
    if about("pack") {
        return packing(&question, turn);
    }
    if about("electricity") {
        return piece("Numbers over time. A chart says it best.", ELECTRICITY, "Electricity", ELECTRICITY_CODE);
    }
    if about("every departure") {
        return departures(turn);
    }
    if about("holiday") {
        let done = messages.iter().map(text).map(|text| text.matches("” is done.").count()).sum::<usize>();
        return holiday(if done > 1 { 3 } else { turn });
    }
    if about("warranty") {
        return warranty(messages.last().map(text).filter(|_| turn > 0));
    }
    if about("film") {
        return film(question.contains("turn on"), turn);
    }
    if about("photos") {
        return piece("", "Here are the latest ones I found.", "Photos", "photos(\"photo\")");
    }
    if about("dentist") {
        return piece(
            "That is in the calendar.",
            "Here it is. Press it if you want to change something.",
            "Dentist",
            DENTIST,
        );
    }
    if about("keep an eye") {
        return keep_an_eye(turn);
    }
    if about("folder") {
        return folder(turn);
    }
    if about("boiler") {
        return Say { text: BOILER, ..Say::default() };
    }
    if about("loan") {
        return Say { text: LOAN, ..Say::default() };
    }
    if about("weekend") {
        return weekend(turn);
    }
    if about("birthday") {
        return birthday(turn);
    }
    if about("secret") {
        return secret(turn);
    }
    if about("long") {
        return Say { text: LONG, ..Say::default() };
    }
    Say { text: HELLO, ..Say::default() }
}

fn in_a_chat(last: &str, turn: usize) -> Say {
    let about = |word: &str| last.contains(word);
    let sql = "select name, starts from events join entities using (id) where name ilike '%dentist%'";
    match turn {
        0 if about("dentist") => {
            Say { calls: vec![("query", json!({ "database": "home", "sql": sql }))], ..Say::default() }
        }
        _ if about("dentist") => {
            Say { text: "Leo is at the dentist on **Wednesday** from 14:15 to 15:00.", ..Say::default() }
        }
        _ if about("shopping list") => shopping().turn(turn),
        _ if about("pack") => packing(last, turn),
        _ if about("electricity") => piece("", ELECTRICITY, "Electricity", ELECTRICITY_CODE),
        _ if about("remind") => Say { text: "I will. You'll hear from me here.", ..Say::default() },
        _ => Say {
            text: "I'm only pretending to be an AI here. Ask me when Leo's dentist appointment is, or to make a \
                   shopping list.",
            ..Say::default()
        },
    }
}

/// Something that the AI builds: what it needs in the database, the screen, and what it says about it.
struct Build {
    thinking: &'static str,
    first: &'static str,
    tables: &'static [&'static str],
    screen: Value,
    last: &'static str,
}

impl Build {
    fn turn(self, turn: usize) -> Say {
        match turn {
            0 => Say {
                thinking: self.thinking,
                calls: vec![("describe_data", json!({ "database": "home" }))],
                ..Say::default()
            },
            1 => Say {
                text: self.first,
                calls: vec![
                    (
                        "change_data",
                        json!({ "database": "home", "summary": "Make a place for it", "statements": self.tables }),
                    ),
                    ("open_screen", json!({})),
                ],
                ..Say::default()
            },
            2 => Say { calls: vec![("save_screen", self.screen)], ..Say::default() },
            _ => Say { text: self.last, ..Say::default() },
        }
    }
}

fn shopping() -> Build {
    Build {
        thinking: "They want a list everybody at home can use. There is no such table yet, so I make one, and a \
                   screen, so that they can tick things off.",
        first: "There is no list for that yet, so I'll build one.",
        tables: &[
            "create table if not exists shopping (id uuid primary key default uuidv7(), name text not null, bought boolean not null default false)",
            "comment on table shopping is 'What the family has to buy.'",
            "insert into shopping (name, bought) values ('Milk', false), ('Rye bread', false), ('Clementines', true), ('Light bulbs for the hall', false), ('Coffee', true)",
        ],
        screen: json!({
            "name": "Shopping", "place": "home", "icon": "basket", "why": "A list of what to buy",
            "about": "What we have to buy",
            "code": include_str!("screens/shopping.js"),
            "trials": [{ "action": "add", "input": { "name": "Matches" } }]
        }),
        last: "There is a **shopping list** now. Everybody at home sees it in their app, and what one of you ticks off \
               is bought for all of you.",
    }
}

/// Puts what people usually take along on the list for the trip they name between quotation marks, or on the next one.
fn packing(question: &str, turn: usize) -> Say {
    let is_private = question.contains("only i see");
    let trip = question.split_once('“').and_then(|(_, rest)| rest.split_once('”')).map_or("", |(trip, _)| trip);
    let trip = trip.replace('\'', "''");
    let database = if is_private { "private" } else { "home" };
    let add = format!(
        "with trip as (
            select l.id from packing_lists l join entities e using (id) left join events on events.id = l.event
            where ('{trip}' = '' or lower(e.name) = '{trip}') and coalesce(events.ends::date, l.ends, current_date) >= current_date
            order by coalesce(events.starts::date, l.starts) nulls last limit 1
        )
        insert into packing_items (list, name)
        select trip.id, thing from trip, unnest(array['Toothbrushes', 'Phone chargers', 'Rain jackets', 'Water bottles', 'Something to read']) thing
        where not exists (select from packing_items known where known.list = trip.id and known.name = thing)
        returning name"
    );
    match turn {
        0 => Say {
            thinking: "First I look at the trip and at what they took along on earlier ones.",
            calls: vec![(
                "query",
                json!({
                    "database": database,
                    "sql": "select e.name as trip, i.name, i.packed_at from packing_items i join entities e on e.id = i.list"
                }),
            )],
            ..Say::default()
        },
        1 => Say {
            calls: vec![(
                "change_data",
                json!({ "database": database, "summary": "Add what goes along on every trip", "statements": [add] }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "I put five things on the list that go along on every trip: **toothbrushes, phone chargers, rain \
                   jackets, water bottles and something to read**. Take off what you don't need.",
            ..Say::default()
        },
    }
}

/// Shows something in the answer that can be used right there.
fn piece(thinking: &'static str, text: &'static str, title: &str, code: &str) -> Say {
    let show = json!({ "title": title, "place": "home", "code": code, "last": true });
    Say { thinking, text, calls: vec![("show", show)], ..Say::default() }
}

/// Shows the room with everything in it, or switches it.
fn film(is_order: bool, turn: usize) -> Say {
    let orders = json!([{ "devices": ["Film evening"], "do": "run" }]);
    match (is_order, turn) {
        (false, _) => piece("They can set it up themselves if I show them the room.", FILM, "Living room", FILM_CODE),
        (true, 0) => Say {
            calls: vec![("use_devices", json!({ "what": "Getting ready for the film", "orders": orders }))],
            ..Say::default()
        },
        (true, _) => Say { text: "Done. Enjoy the film!", ..Say::default() },
    }
}

fn weekend(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "First I look at who is at home and what they already have planned.\n\nThen I can suggest \
                       something that suits everybody, also Leo, who is the youngest.",
            calls: vec![
                (
                    "query",
                    json!({ "database": "home", "sql": "select e.name, p.birthday from people p join entities e using (id)" }),
                ),
                ("search", json!({ "query": "things the family likes to do at the weekend" })),
            ],
            ..Say::default()
        },
        _ => piece("", WEEKEND, "The weekend", WEEKEND_CODE),
    }
}

/// Finds the answer on a receipt that somebody photographed. `found` is what the search says.
fn warranty(found: Option<String>) -> Say {
    let Some(found) = found else {
        return Say {
            thinking: "There may be a receipt for it, perhaps in Norwegian.",
            calls: vec![(
                "search",
                json!({ "query": "warranty dishwasher garanti oppvaskmaskin", "kinds": ["photo"] }),
            )],
            ..Say::default()
        };
    };
    let rest = found.split_once(", id ");
    let id = rest.and_then(|(_, id)| id.get(..36));
    match id {
        Some(id) => piece(
            "",
            "Yes, until **14 March 2028**. You bought it on 14 March 2025, and the receipt gives it three years. Here it is:",
            "The receipt",
            &format!("photos([\"{id}\"])"),
        ),
        None => Say {
            text: "I can't find a receipt for it. If you still have it, take a photo of it and I'll remember.",
            ..Say::default()
        },
    }
}

/// Has helpers, whose work can be looked at.
fn holiday(turn: usize) -> Say {
    let help = |way: &str| {
        let task = format!(
            "Find every departure of the {way} to Bergen on the 10th of July, and say which one suits a family with children best."
        );
        ("delegate", json!({ "title": format!("The {way}"), "task": task }))
    };
    match turn {
        0 => Say {
            thinking: "Two things to compare that have nothing to do with each other. Two helpers can look at the same time.",
            text: "I'm having two helpers look at both.",
            calls: vec![help("train"), help("ferry")],
            ..Say::default()
        },
        1 => Say { text: "They are at it. I'll tell you as soon as I know more.", ..Say::default() },
        2 => Say { text: "The first answer is here. One more to go.", ..Say::default() },
        _ => Say {
            text: "Take the **train** at 08:25. It is there in time for dinner, and there is a carriage with a play area. \
                   The ferry only leaves in the evening.",
            ..Say::default()
        },
    }
}

/// Something with a long answer, and with a password that nobody should see in it.
fn departures(turn: usize) -> Say {
    let sql = "select n, 'Oslo S' as \"from\", 'Bergen' as \"to\", '05:25'::time + n * interval '3 minutes' as leaves,\n    \
               'password: tr4velcard' as login\nfrom generate_series(1, 300) n\norder by n";
    match turn {
        0 => Say {
            thinking: "The timetable first.",
            calls: vec![("query", json!({ "database": "home", "sql": sql }))],
            ..Say::default()
        },
        _ => Say { text: "The one at **08:25** suits best. It has a carriage for families.", ..Say::default() },
    }
}

fn birthday(turn: usize) -> Say {
    match turn {
        0 => Say {
            text: "What a nice thing to plan! One question first.",
            calls: vec![(
                "ask_person",
                json!({
                    "question": "What kind of party would Leo like?",
                    "choices": ["Swimming with friends", "A treasure hunt at home", "Just the family"]
                }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "Lovely, that's what it will be. I'll remind you **three weeks before**, so that there is time for \
                   invitations. Do you want me to write them?",
            ..Say::default()
        },
    }
}

/// Plans work, learns and says something later, so that there is something behind the scenes.
fn keep_an_eye(turn: usize) -> Say {
    let plan = |title: &str, instructions: &str, time: Value| {
        ("create_schedule", json!({ "title": title, "instructions": instructions, "time": time }))
    };
    match turn {
        0 => Say {
            thinking: "They want me to look after things without being asked. I plan that and write down what I need.",
            calls: vec![
                (
                    "remember",
                    json!({
                        "text": "Bob drinks his coffee black and is not to be disturbed before 7.",
                        "quote": "I drink my coffee black, and please don't disturb me before 7."
                    }),
                ),
                ("remember", json!({ "text": "Emma is allergic to nuts.", "quote": "Emma is allergic to nuts." })),
                (
                    "save_skill",
                    json!({
                        "name": "weekly plan",
                        "about": "How to put together the plan for the week",
                        "text": "1. Read the calendar of the coming week and look for days with little time.\n\
                                 2. Look at the weather before planning anything in the garden.\n\
                                 3. Three lines are enough. Bob reads it with his first coffee.",
                        "why": "Learned while planning"
                    }),
                ),
            ],
            ..Say::default()
        },
        1 => Say {
            calls: vec![
                plan(
                    "Plan for the day",
                    "Look at the calendar, the weather and the open chores, and send Bob three lines about the day.",
                    json!({ "cron": "0 7 * * MON-FRI" }),
                ),
                plan(
                    "Water the plants",
                    "Remind everybody who is at home, unless it rained during the night.",
                    json!({ "cron": "30 18 * * TUE,SAT" }),
                ),
                (
                    "create_schedule",
                    json!({
                        "title": "New wishes",
                        "instructions": "Tell Bob when somebody at home has a new wish.",
                        "time": { "every_minutes": 5 },
                        "only_when_changed": { "home_query": "select count(*) from entities where kind = 'wish'" }
                    }),
                ),
            ],
            ..Say::default()
        },
        2 => Say {
            calls: vec![(
                "notify",
                json!({
                    "title": "Frost tonight",
                    "text": "It will be 4 degrees below zero. The lemon tree is still outside, so better take it in \
                             before dinner."
                }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "I'll look after it from now on. You get a short **plan for the day** every weekday at seven, and I \
                   remind you of the plants on Tuesdays and Saturdays.",
            ..Say::default()
        },
    }
}

/// Only works when the person has picked a folder.
fn folder(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "I look at what is there first.",
            calls: vec![("list_files", json!({ "depth": 2 }))],
            ..Say::default()
        },
        1 => Say {
            text: "I'll write down what I found.",
            calls: vec![(
                "write_file",
                json!({ "path": "overview.md", "text": "# What is in here\n\nA few files about the garden.\n" }),
            )],
            ..Say::default()
        },
        2 => Say {
            calls: vec![("run_command", json!({ "command": "ls -la", "purpose": "To see that the file is there." }))],
            ..Say::default()
        },
        _ => Say { text: "There is an **overview.md** in your folder now.", ..Say::default() },
    }
}

fn secret(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "This is about something private, so I look in Bob's own space.",
            calls: vec![("query", json!({ "database": "private", "sql": "select 'A telescope for Emma' as present" }))],
            ..Say::default()
        },
        1 => Say {
            calls: vec![(
                "change_data",
                json!({
                    "database": "home",
                    "summary": "Add “A telescope for Emma” to the family's wishes",
                    "statements": ["insert into entities (kind, name) values ('wish', 'A telescope for Emma')"]
                }),
            )],
            ..Say::default()
        },
        _ => Say { text: "All right. Your secret is safe with me.", ..Say::default() },
    }
}

const HELLO: &str = "Hello! I'm only **pretending** to be an AI, so that you can try out the app without an account \
    anywhere. Everything around me is real, though: when I make something, it really appears in your hub.\n\n\
    Try one of these:\n\n\
    - *Make a shopping list for us*, to see me build something\n\
    - *What should we pack for our next trip?*, to put things on its list\n\
    - *How much electricity do we use?*, for a chart\n\
    - *When is Leo's dentist appointment?*, for an event you can change right here\n\
    - *What should we do this weekend?*, for a plan with choices\n\
    - *The boiler hums. What should I check?*, for a diagram\n\
    - *How is the payment of our loan worked out?*, for formulas\n\
    - *Should we take the train or the ferry on our holiday?*, to see helpers at work\n\
    - *Show me some photos*, for photos\n\
    - *Plan Leo's birthday*, and I'll ask you a question\n\
    - *Share my secret*, and I'll need your permission";

const BOILER: &str = r#"Mostly it is air in the pipes or too little pressure. Go through it in this order:

```mermaid
flowchart TD
    A[The boiler hums] --> B{Is the pressure<br/>under 1 bar?}
    B -->|Yes| C[Fill it up to 1.5 bar]
    B -->|No| D[Let the air out of the radiators]
    C --> E{Does it still hum?}
    D --> E
    E -->|No| F([Done])
    E -->|Yes| G[Call the plumber]
```

If you smell gas, leave the house first and call from outside."#;

const LOAN: &str = r#"The bank uses a fixed payment, so you pay the same every month while the part that is interest shrinks. With the loan \(L\), the monthly rate \(r\) and \(n\) months it is

$$M = L \cdot \frac{r(1+r)^n}{(1+r)^n - 1}$$

For 3 000 000 kr at 5.1 % a year over 25 years, \(r = \frac{0.051}{12} = 0.00425\) and \(n = 25 \times 12 = 300\):

\[
\begin{aligned}
M &= 3\,000\,000 \cdot \frac{0.00425 \cdot 1.00425^{300}}{1.00425^{300} - 1} \\
  &\approx 17\,713 \text{ kr}
\end{aligned}
\]

One more thing: a fee of $5 and another of $10 are not formulas."#;

const WEEKEND: &str = "It's just before Christmas, and everybody is at home. The light is lovely until about three, \
    so I would go outside on Saturday and bake on Sunday. This is what you have already, and what I would add:";

const WEEKEND_CODE: &str = r#"
function view() {
    const saturday = add_days(today, (6 - new Date(today).getUTCDay() + 7) % 7);
    return [
        agenda(saturday, add_days(saturday, 1)),
        list([
            { title: "Take the sledges up the hill", text: "Pack cocoa and buns", icon: "mountain", color: "blue", end: "13:00" },
            { title: "Bake with Rose", text: "Leo does the icing", icon: "cookie", color: "orange", end: "Sunday" },
        ], { title: "My ideas" }),
        row(button("Put both in the calendar", ask("Put both in the calendar"), { primary: true }),
            button("Something calmer", ask("I would like something calmer"))),
    ];
}"#;

const FILM: &str = "I can dim the lamps and close the blinds for you. Or set it up as you like it, right here:";

const FILM_CODE: &str = r#"[
    devices({ room: "Living room" }),
    row(button("Film evening", ask("Turn on Film evening"), { primary: true, icon: "tv" })),
]"#;

const ELECTRICITY: &str = "It went up when it got cold, as every year. The car is what you can do most about: it charges \
    when electricity costs the most.";

const ELECTRICITY_CODE: &str = r#"[
    grid([stat("December so far", "1 140 kWh", { icon: "energy", color: "yellow" }),
          stat("Same days last year", "1 235 kWh", { note: "8% less now", icon: "loss", color: "green" })]),
    chart("bar", ["Jul", "Aug", "Sep", "Oct", "Nov", "Dec"], [
        { name: "Heating", values: [120, 140, 380, 720, 1050, 780] },
        { name: "Car", values: [310, 290, 330, 340, 360, 240] },
        { name: "Everything else", values: [260, 270, 280, 300, 320, 120] },
    ], { unit: "kWh" }),
    row(button("Charge the car at night", ask("Charge the car at night from now on"))),
]"#;

const DENTIST: &str = r#"
function view() {
    const [found] = sql`select id from events join entities using (id) where name ilike '%dentist%' limit 1`;
    return [found ? event(found.id) : empty("No dentist in the calendar", { icon: "tooth" })];
}"#;

const LONG: &str = "Here is how the hub finds the next full moon. It is a small calculation:\n\n\
    ```rust\nfn next_full_moon(after: Date) -> Date {\n    let days = (after - KNOWN_FULL_MOON).get_days() as f64;\n    \
    let rounds = (days / MONTH).ceil();\n    KNOWN_FULL_MOON + ((rounds * MONTH).round() as i64).days()\n}\n```\n\n\
    `MONTH` is 29.530588 days, the average time from one full moon to the next. The real time varies by a few hours, \
    because the moon's path is not a circle.\n\n\
    ### What that means\n\n\
    - The day is almost always right\n- The hour is not, so I don't show it\n- For eclipses you need a better \
    calculation, such as [the one by Jean Meeus](https://en.wikipedia.org/wiki/Astronomical_Algorithms)\n\n\
    If you want, I can put every full moon of next year in the calendar.";
