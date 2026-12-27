//! A model that only pretends. It lets the AI of the test home do real things, such as making a page, without
//! an account anywhere. What it says is written down here and depends on words in the question.

use std::{
    convert::Infallible,
    net::SocketAddr,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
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
        Audience,
        ai::{AiModel, AiPrice, AiProtocol, AiProvider, AiSettings, ConversationState, NewConversation},
    },
};
use jiff::ToSpan;
use serde_json::{Value, json};

use crate::{
    access, clinic, coding, connectors, day, designs, filing, ideas, letters, mail, photos, posts, pretend_web,
    projects, tasks, wiki,
};

/// Where the model of a hub is. Always the same for one hub, because it remembers where its AI is. And another one for
/// each hub, because two test homes that run side by side can be of different ages.
fn address(hub: SocketAddr) -> SocketAddr {
    ([127, 0, 0, 1], 40_196 + hub.port() % 10_000).into()
}

/// Of the model and of its provider.
pub const NAME: &str = "Pretend";

/// The provider that counts as one outside of the home.
const ELSEWHERE: &str = "Pretend elsewhere";

/// The provider that searches the web, and its model.
const SEARCHER: &str = "Pretend search";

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
    let app = Router::new()
        .route("/v1/chat/completions", post(answer))
        .route("/v1/models", get(models))
        .merge(pretend_web::router(address(hub)))
        .merge(clinic::router(address(hub)));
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
        account: None,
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
        // Who wants a key wants money, so there are costs and limits to look at.
        key: Some("pretend".into()),
        has_key: true,
        ..provider.clone()
    };
    let searcher = AiProvider {
        name: SEARCHER.into(),
        protocol: AiProtocol::Claude,
        address: Some(format!("http://{}", address(hub))),
        key: Some("pretend".into()),
        has_key: true,
        account: None,
    };
    settings.providers.extend([provider, outside, searcher]);
    let quick = AiModel { name: format!("{NAME}, quick"), model: "pretend-quick".into(), ..model.clone() };
    let broke =
        AiModel { name: format!("{NAME}, broke"), provider: ELSEWHERE.into(), model: BROKE.into(), ..model.clone() };
    let price = Some(AiPrice { input: 4., cached: 0.2, output: 20. });
    let paid = AiModel { name: format!("{NAME}, paid"), provider: ELSEWHERE.into(), price, ..model.clone() };
    let search = AiModel {
        name: SEARCHER.into(),
        provider: SEARCHER.into(),
        model: pretend_web::MODEL.into(),
        web_search: true,
        price: Some(AiPrice { input: 0.1, cached: 0.01, output: 0.5 }),
        ..model.clone()
    };
    settings.models.splice(0..0, [model, quick, broke, paid, search]);
    settings.standins = vec![format!("{NAME}, quick"), SEARCHER.into()];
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
    settings.providers.retain(|provider| ![NAME, ELSEWHERE, SEARCHER].contains(&provider.name.as_str()));
    settings.models.retain(|model| ![NAME, ELSEWHERE, SEARCHER].contains(&model.provider.as_str()));
    let is_there = |name: &String| settings.models.iter().any(|model| model.name == *name);
    settings.small_model = settings.small_model.take().filter(is_there);
    settings.standins.retain(is_there);
}

/// Has a few conversations, so that there is something to look at.
pub async fn move_in(owner: &Session) -> anyhow::Result<()> {
    for question in [
        "What can you do for us?",
        "Can you keep an eye on a few things for me? I drink my coffee black, and please don't disturb me before 7. Emma is \
         allergic to nuts.",
        "Make a page for our game nights",
        "How much electricity do we use?",
        "When is Leo's dentist appointment?",
        "What should we do this weekend?",
        "Get the living room ready for a film",
        "The boiler hums. What should I check?",
    ] {
        ask(owner, question).await?;
    }
    projects::fill(owner).await?;
    tasks::fill(owner).await?;
    change_the_app(owner).await?;
    designs::fill(owner).await
}

/// Lets it add something to pages of the app, as a family would want it.
pub async fn change_the_app(owner: &Session) -> anyhow::Result<()> {
    ask(owner, "I want to see who drives on every event in the calendar").await?;
    ask(owner, "Can the page of each person show their sizes?").await
}

/// Starts a conversation with it, and waits for the answer.
pub async fn ask(owner: &Session, question: &str) -> anyhow::Result<()> {
    let id = owner.ai().start(&NewConversation::default()).await?.id;
    owner.ai().say(id, question).await?;
    projects::wait(owner, id).await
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
            pause(60).await;
        }
        for words in few_words(&say.made) {
            yield chunk(json!({ "content": words }));
            pause(70).await;
        }
        for (index, (name, input)) in say.calls.iter().enumerate() {
            pause(500).await;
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

/// Whether it takes its time.
static IS_WATCHED: AtomicBool = AtomicBool::new(false);

/// From now on it writes as slowly as a real one, for people who look at it. A home is ready sooner without that.
pub fn be_watched() {
    IS_WATCHED.store(true, Ordering::Relaxed);
}

pub async fn pause(milliseconds: u64) {
    if IS_WATCHED.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(milliseconds)).await;
    }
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
        message["role"] == "user" && !is_from_hub && !text.contains("Helper “")
    };
    let question = messages.iter().rfind(is_person).map(text).unwrap_or_default().to_lowercase();
    // How often the model has already been asked since the person wrote.
    let since = messages.iter().rposition(|message| is_person(&message)).unwrap_or_default();
    let turn = messages[since..].iter().filter(|message| message["role"] == "assistant").count();
    let about = |word: &str| question.contains(word);
    // The hub may add a note after the result.
    let result = || messages[since..].iter().rfind(|message| message["role"] == "tool").map(text);

    let is_told =
        |words: &str| messages.iter().any(|message| message["role"] != "user" && text(message).contains(words));
    // The hub shows a chat as lines that begin with the time, and the last one is what is new.
    let last = question.lines().rfind(|line| line.starts_with('[')).unwrap_or_default();
    if is_told("Decide whether the AI should say something now") {
        let is_for_me = ["dentist", "shopping list", "pack", "remind", "electricity", "snow"]
            .iter()
            .any(|word| last.contains(word));
        return Say { text: if is_for_me { "speak" } else { "quiet" }, ..Say::default() };
    }
    if is_told("You look after a family's photo") {
        return photos::seen(&question, is_told);
    }
    if is_told("Decide whether they have asked for that") {
        let is_for_all = ["keep track of the boiler", "shopping list"].iter().any(|words| about(words));
        return Say { text: if is_for_all { "yes" } else { "no" }, ..Say::default() };
    }
    if is_told("Decide whether that needs a yes") {
        let text = match () {
            () if about("order") => "yes",
            () if about("change appointment") => "book",
            () => "no",
        };
        return Say { text, ..Say::default() };
    }
    if is_told("Someone who lives here is about to share something") {
        return access::second_look(&question);
    }
    if is_told("Somebody writes to their assistant") {
        return Say { text: goes_to(&question), ..Say::default() };
    }
    if is_told("Here you are a member of a chat") {
        return in_a_chat(last, turn);
    }
    if is_told("home hub keeps what they will want to know again") {
        // The hub puts a number in front of every message.
        let new = question.split_once("<new>").map_or("", |(_, new)| new);
        let made = new.lines().find_map(|line| {
            let mia = line.contains("strawberries").then_some("Mia cannot have strawberries, she gets a rash");
            let fact = mia.or_else(|| ideas::kept(line))?;
            Some(format!("{}: {fact}", line.split(' ').next()?.parse::<u32>().ok()?))
        });
        return Say { made: made.unwrap_or_else(|| "none".into()), ..Say::default() };
    }
    if is_told("A family has a wall at home for short notes") {
        return Say { made: posts::ends(&question), ..Say::default() };
    }
    if is_told("a sentence that someone wants to keep of them for years") {
        return Say { text: "yes", ..Say::default() };
    }
    if is_told("Their home hub keeps a to-do list for each of them") {
        // The same numbers as above. Bob takes the sledges up.
        let new = question.split_once("<new>").map_or("", |(_, new)| new);
        let today = jiff::ZonedDateTime::now().date();
        let made = new.lines().find_map(|line| {
            let sledges = line.contains("i'll do it tonight");
            let sledges = sledges.then(|| format!("Bob Berg | {today} | Get the sledges from the cellar"));
            let to_do = sledges.or_else(|| ideas::to_do(line))?;
            Some(format!("{} | {to_do}", line.split(' ').next()?.parse::<u32>().ok()?))
        });
        return Say { made: made.unwrap_or_else(|| "none".into()), ..Say::default() };
    }
    if is_told("something that would go on the to-do list of one of the people") {
        return Say { text: "yes", ..Say::default() };
    }
    if is_told("You sort what is on a family's calendar") {
        return Say { made: day::natures(&question), ..Say::default() };
    }
    if is_told("You write the one line at the top of the home screen") {
        return Say { made: day::line(&messages.last().map(text).unwrap_or_default()), ..Say::default() };
    }
    if is_told("and you maintain the wiki of a chat") {
        return Say { text: "The wiki is up to date.", ..Say::default() };
    }
    if is_told("and you maintain the wiki of") {
        let of = if is_told("the wiki of a family") { Audience::Home } else { Audience::Private };
        let results: Vec<String> =
            messages[since..].iter().filter(|message| message["role"] == "tool").map(text).collect();
        return wiki::keep(of, &question, &results.join("\n"), turn);
    }
    if is_told("Decide whether there is one thing it should") {
        return ideas::noticed(&question);
    }
    if is_told("Decide whether something follows from it") {
        return ideas::follows(&question);
    }
    if is_told("# Nobody has asked for this") {
        return ideas::look_into(&question, turn, is_told("You may also act here"));
    }
    let wants = |message: &Value| text(message).contains("They want it. You can do everything");
    if let Some(at) = messages.iter().rposition(wants) {
        let turn = messages[at..].iter().filter(|message| message["role"] == "assistant").count();
        return ideas::wanted(turn, &text(&messages[at]));
    }
    if is_told("Someone has written down what they want from their assistant from now on") {
        return Say { made: tasks::which_need_one(&question), ..Say::default() };
    }
    if is_told("Here you set up a task") {
        return tasks::set_up(&question, turn);
    }
    if is_told("uploaded files without saying where they belong") {
        return filing::put_away(&question, turn);
    }
    if is_told("tasks here. Each time is a conversation of its own")
        && let Some(say) = tasks::work(&question, turn)
    {
        return say;
    }
    if about("nobody is waiting for you now") {
        return Say { text: "There is nothing to change.", ..Say::default() };
    }
    if about("call sort_letter now") {
        return Say { calls: vec![("sort_letter", letters::sorted(&question))], ..Say::default() };
    }
    let given = messages.iter().rfind(is_person).and_then(letters::given);
    if let Some(input) = given {
        return match turn {
            0 => Say { calls: vec![("read_letter", input)], ..Say::default() },
            _ => Say { text: letters::about(&messages.last().map(text).unwrap_or_default()), ..Say::default() },
        };
    }
    if is_told("has an assistant that takes care of what comes in") {
        return Say { calls: vec![("decide", mail::arrivals::decided(&question))], ..Say::default() };
    }
    if is_told("Something came in for") {
        if about("title: new letter from fjord clinic") {
            return clinic::visit(result().as_deref());
        }
        return mail::arrivals::work(&question, turn);
    }
    if is_told("You sort the new mail of one person") {
        return Say { calls: vec![("sort_mail", mail::sorted(&question))], ..Say::default() };
    }
    if is_told("You look at emails that one person has sent") {
        return Say { calls: vec![("check_sent", mail::checked(&question))], ..Say::default() };
    }
    if is_told("You read one conversation from a person's mail") {
        return Say { calls: vec![("note_down", mail::noted(&question))], ..Say::default() };
    }
    if is_told("You write an email for a person") {
        return Say { calls: vec![("write_mail", mail::written(&question))], ..Say::default() };
    }
    if about("write its title") {
        let text = match () {
            () if about("order the stroller") => "Order the stroller",
            () if about("clinic") => "Letter from the clinic",
            () if about("stroller") => "Price of a travel stroller",
            () if about("engineer-visit") => "Engineer visit from FibreNet",
            () if about("football-season") => "Football in spring",
            () if about("oliver") => "Oliver's birthday party",
            () if about("can you do") => "What the assistant can do",
            () if about("this weekend") => "Ideas for the weekend",
            () if about("birthday page") || about("pocket money") => coding::title(&question),
            () if about("birthday") => "Planning a birthday",
            () if about("boarding pass") => "The flight to Lisbon",
            () if about("game of snake") => "Snake and other programs",
            () if about("bread") => "Bread in the oven",
            () if about("personal number") => "Emma's personal number",
            () if about("next bus") => "The next bus",
            () if about("mortgage") => "The mortgage",
            () if about("sits where") => "Seats at the table",
            () if about("postcard") => "A postcard",
            () if about("keep up her reading") => "Emma's reading",
            () if about("game night") => "A page for game nights",
            () if about("shopping") => "Added to the shopping list",
            () if about("who drives") => "Drivers for events",
            () if about("their sizes") => "Sizes for everyone",
            () if about("pack") => "What to pack",
            () if about("electricity") => "Our electricity use",
            () if about("keep track of the boiler") => "Boiler service and pressure",
            () if about("boiler") => "Humming boiler",
            () if about("notebook") => "The notebook",
            () if about("film") => "Living room for a film",
            () if about("loan") => "Loan payments",
            () if about("erik") => "The boat",
            () if about("holiday") => "Train or ferry",
            () if about("warranty") => "The dishwasher's warranty",
            () if about("photos") => "Photos of us",
            () if about("dentist") => "Leo's dentist appointment",
            () if about("keep an eye") => "Daily plan and reminders",
            () if about("folder") => "Notes from the folder",
            () if about("physio") || about("another time") => "Another time for physio",
            () => "Another question",
        };
        return Say { text, ..Say::default() };
    }
    if is_told("in one folder on their own computer")
        && let Some(say) = coding::turn(&question, turn)
    {
        return say;
    }
    if let Some(say) = designs::turn(&question, turn) {
        return say;
    }
    if about("who drives") {
        return drivers().turn(turn);
    }
    if about("their sizes") {
        return sizes().turn(turn);
    }
    if about("next to the calendar") {
        return beside_the_calendar().turn(turn);
    }
    if about("notice board") {
        return notice_board().turn(turn);
    }
    if about("game night") {
        return game_nights().turn(turn);
    }
    if about("plants alive") {
        return plants().turn(turn);
    }
    if about("lend out") {
        return loans().turn(turn);
    }
    if about("personal number") {
        return access::personal_number(turn, &result().unwrap_or_default());
    }
    if about("shopping") {
        return shopping(turn);
    }
    if about("pack") {
        return packing(&question, turn);
    }
    if about("keep track of the boiler") {
        return boiler(turn, &result().unwrap_or_default());
    }
    if about("electricity") {
        return piece("This is best shown as a chart.", ELECTRICITY, "Electricity", ELECTRICITY_CODE);
    }
    if about("order the stroller") {
        return pretend_web::order(result().as_deref());
    }
    if about("clinic") {
        return clinic::visit(result().as_deref());
    }
    if about("in the shop") {
        return pretend_web::in_the_shop(turn);
    }
    if about("stroller") {
        return pretend_web::stroller(turn);
    }
    if about("every departure") {
        return departures(turn);
    }
    if about("holiday") {
        let done = messages.iter().map(text).map(|text| text.matches("” finished.").count()).sum::<usize>();
        return holiday(if done > 1 { 3 } else { turn });
    }
    if about("warranty") {
        return warranty(messages.last().map(text).filter(|_| turn > 0));
    }
    if about("erik") {
        return mail::tell_erik(messages.last().map(text).filter(|_| turn > 0), turn);
    }
    if about("notebook") {
        return connectors::notebook(&question, turn);
    }
    if about("film") || about("turn on movie night") {
        return film(question.contains("turn on"), turn);
    }
    if about("photos") {
        return piece("", "Here are your latest photos.", "Photos", "photos(\"photo\")");
    }
    if about("dentist") {
        return piece(
            "That is in the calendar.",
            "Here's the appointment. Select it to make changes.",
            "Dentist",
            DENTIST,
        );
    }
    if about("keep an eye") {
        return keep_an_eye(turn);
    }
    if let Some(say) = coding::in_any_chat(&question, turn) {
        return say;
    }
    if about("folder") {
        return folder(turn);
    }
    if about("physio") || about("another time") {
        return another_time(&question, turn, &messages.last().map(text).unwrap_or_default());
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

/// Where something belongs that somebody just says: to a project that it names, on with the newest chat, or to nothing.
fn goes_to(question: &str) -> &'static str {
    const PROJECTS: [&str; 4] = ["P1", "P2", "P3", "P4"];
    let words = question.split_once("<message>").map_or("", |(_, words)| words);
    let named = question.split("<project number=").skip(1).position(|project| {
        let name = project.split("name=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_default();
        name.split_whitespace().last().is_some_and(|word| words.contains(word))
    });
    match named {
        Some(place) => PROJECTS.get(place).copied().unwrap_or("new"),
        None if words.trim_start().starts_with("and ") => "1",
        None => "new",
    }
}

fn in_a_chat(last: &str, turn: usize) -> Say {
    let about = |word: &str| last.contains(word);
    let sql = "select name, starts from events join entities using (id) where name ilike '%dentist%'";
    match turn {
        0 if about("dentist") => {
            Say { calls: vec![("query", json!({ "database": "home", "sql": sql }))], ..Say::default() }
        }
        _ if about("dentist") => {
            Say { text: "Leo has a dentist appointment on Wednesday from 14:15 to 15:00.", ..Say::default() }
        }
        // Whoever comes second has read the answer of the other one, and knows something that is not in it.
        _ if about("snow") && about("(the ai of ") => {
            Say { text: "The last part of the road is steep, so take snow chains.", ..Say::default() }
        }
        _ if about("snow") => Say {
            text: "There's about 30 cm on the ground, and another 10 cm of snow is expected on Saturday.",
            ..Say::default()
        },
        _ if about("shopping list") => shopping(turn),
        _ if about("pack") => packing(last, turn),
        _ if about("electricity") => piece("", ELECTRICITY, "Electricity", ELECTRICITY_CODE),
        _ if about("remind") => Say { text: "OK. I'll notify you here.", ..Say::default() },
        _ => Say {
            text: "I'm a test AI and only know a few answers. Ask me when Leo's dentist appointment is, or to add to the \
                   shopping list.",
            ..Say::default()
        },
    }
}

/// Finds another time for Bob's physio, which is in the way when Leo has to be somewhere, and shows what that leads to.
fn another_time(question: &str, turn: usize, last: &str) -> Say {
    let tomorrow = jiff::ZonedDateTime::now().date().saturating_add(1.day());
    // There is coffee with Rose on the day after.
    let (day, hour, minute) =
        if question.contains("tomorrow") { (tomorrow, 18, 30) } else { (tomorrow.saturating_add(1.day()), 15, 15) };
    let start = day.at(hour, minute, 0, 0);
    let summary = format!("Move Physio to {}", start.strftime("%A at %H:%M"));
    let change = |mode: &str| {
        let sql = format!(
            "update events set starts = '{start}', ends = '{}' where id in (select id from entities where name = 'Physio')",
            start.saturating_add(1.hour())
        );
        let input = json!({ "database": "private", "summary": summary, "statements": sql, "mode": mode });
        vec![("change_data", input)]
    };
    match turn {
        0 => Say {
            thinking: "I should check for conflicts before I suggest a time.",
            calls: change("try"),
            ..Say::default()
        },
        1 => Say { calls: change("preview"), ..Say::default() },
        _ if last.contains("updated preview") => Say { calls: change("preview"), ..Say::default() },
        _ if last.contains("chose Apply") => Say { text: "I moved Physio.", ..Say::default() },
        _ => Say { text: "OK, I won't move Physio.", ..Say::default() },
    }
}

/// Something that the AI builds: what it needs in the database, the screen, and what it says about it.
struct Build {
    thinking: &'static str,
    first: &'static str,
    /// What the tables are for.
    keeps: &'static str,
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
                calls: (!self.tables.is_empty())
                    .then(|| {
                        let tables = json!({ "database": "home", "summary": self.keeps, "statements": self.tables });
                        ("change_data", tables)
                    })
                    .into_iter()
                    .chain([("open_screen", json!({}))])
                    .collect(),
                ..Say::default()
            },
            2 => Say { calls: vec![("save_screen", self.screen)], ..Say::default() },
            _ => Say { text: self.last, ..Say::default() },
        }
    }
}

/// What the friends ask for.
pub const PLANTS: &str = "Can you help us keep our plants alive?";

fn plants() -> Build {
    Build {
        thinking: "They forget to water them. I create a table for the plants and a page that says which ones need water.",
        first: "I'll create a page that shows which plants need water today.",
        keeps: "Keep track of the plants",
        tables: &[
            "create table if not exists plants (id uuid primary key references entities on delete cascade, spot text, \
             every integer not null default 7, watered date not null default current_date, \
             who uuid references people on delete set null)",
            "comment on table plants is 'Plants at home, how many days they can go without water, and who waters them.'",
            "with new as (insert into entities (kind, name) values ('plant', 'Basil'), ('plant', 'Monstera') returning id) \
             insert into plants (id, spot, watered) select id, 'Kitchen', current_date - 7 from new",
        ],
        screen: json!({
            "name": "Plants", "place": "home", "icon": "plant", "why": "Water the plants on time",
            "about": "Which plants need water today, and who waters them",
            "code": include_str!("screens/plants.js"),
        }),
        last: "The page Plants is ready. It shows which plants need water today.",
    }
}

/// What the friends would like to have.
fn loans() -> Build {
    Build {
        thinking: "No page here does that. I create a table for what is lent out, and a page that says who has it.",
        first: "There's nothing like it yet, so I'll create a page.",
        keeps: "Keep track of what's lent out",
        tables: &[
            "create table if not exists loans (id uuid primary key references entities on delete cascade, \
             borrower text not null, since date not null default current_date, back date)",
            "comment on table loans is 'What we have lent out, to whom, and when it came back.'",
            "with new as (insert into entities (kind, name) values ('loan', 'Drill'), ('loan', 'Tent') returning id, name) \
             insert into loans (id, borrower, since) select id, case name when 'Tent' then 'Kari' else 'Erik' end, \
             current_date - case name when 'Tent' then 41 else 5 end from new",
        ],
        screen: json!({
            "name": "Lent out", "place": "home", "icon": "handshake", "why": "Know who has our things",
            "about": "What you lent out, to whom and since when",
            "code": include_str!("screens/loans.js"),
        }),
        last: "The page Lent out is ready. To send it to the other home, open it and select **Send a copy** in its menu.",
    }
}

fn game_nights() -> Build {
    Build {
        thinking: "They want to see who wins. No page keeps track of that yet, so I create a table for the games, and a \
                   page with a chart.",
        first: "There's nothing for game nights yet, so I'll create a page.",
        keeps: "Keep track of who wins",
        tables: &[
            "create table if not exists games (id uuid primary key default uuidv7(), name text not null, winner uuid \
             references people on delete set null, played date not null default current_date)",
            "comment on table games is 'Games the family has played, and who won.'",
            "insert into games (name, winner, played) select game, (select id from people join entities e using (id) \
             order by e.name like who || '%' desc, md5(e.name || days) limit 1), current_date - days from (values ('Yahtzee', 'Emma', 1), \
             ('Memory', 'Leo', 1), ('Chess', 'Bob', 6), ('Ludo', 'Leo', 8), ('Scrabble', 'Rose', 13), \
             ('Yahtzee', 'Alice', 15), ('Memory', 'Leo', 20)) played (game, who, days) \
             where not exists (select from games)",
        ],
        screen: json!({
            "name": "Game nights", "place": "home", "icon": "trophy", "why": "Keep track of who wins",
            "about": "What you played and who won",
            "code": include_str!("screens/games.js"),
        }),
        last: "The page Game nights is ready. Everyone at home can see it in the app and add games.",
    }
}

/// Makes the tables that the page about the boiler shows. The newest service rests on what Bob has told everyone.
fn boiler(turn: usize, result: &str) -> Say {
    let tables = [
        "create table boiler_services (id uuid primary key default uuidv7(), day date not null, work text not null, \
         cost numeric(10, 2), done_by text, paid boolean not null default false, \
         booked text check (booked in ('By phone', 'Online')))",
        "comment on table boiler_services is 'Every service and repair of the boiler'",
        "comment on column boiler_services.work is 'Service for the yearly one, otherwise what was repaired'",
        "comment on column boiler_services.cost is 'In NOK, with tax'",
        "comment on column boiler_services.done_by is 'The technician and the company'",
        "insert into boiler_services (day, done_by, work, cost, paid, booked) values \
         ('2022-10-03', 'Rune, Oslo Varme', 'Service', 1890, true, 'By phone'), \
         ('2023-10-12', 'Rune, Oslo Varme', 'Service', 1950, true, 'By phone'), \
         ('2024-02-08', 'Ida, Oslo Varme', 'New flue gas sensor', 3480, true, 'By phone'), \
         ('2024-10-09', 'Rune, Oslo Varme', 'Service', 2050, true, 'Online'), \
         ('2025-10-21', 'Rune, Oslo Varme', 'Service', 2190, true, 'Online')",
        "create table boiler_pressure (day date primary key, bar numeric(3, 2) not null)",
        "comment on table boiler_pressure is 'What the needle of the boiler shows when the heating is cold, in bar.'",
        "insert into boiler_pressure select current_date - 7 * weeks, \
         round((case when weeks > 9 then 1.72 - 0.035 * (24 - weeks) else 1.58 - 0.02 * (9 - weeks) end)::numeric, 2) \
         from generate_series(0, 24) weeks",
        "create table electricity (day date primary key, kwh numeric(6, 1) not null, price numeric(6, 2) not null)",
        "comment on table electricity is 'What the meter in the hall says for each day'",
        "comment on column electricity.price is 'The average of the day in NOK for one kWh'",
        "insert into electricity select current_date - days, \
         round((38 + 22 * cos((extract(doy from current_date - days) - 20) / 58.1) + 4 * sin(days * 1.7))::numeric, 1), \
         round((0.92 + 0.38 * cos((extract(doy from current_date - days) - 20) / 58.1) + 0.12 * sin(days * 2.3))::numeric, 2) \
         from generate_series(1, 640) days",
    ];
    let notes = "- `work` is “Service” for the yearly service. A repair says what was replaced.\n\
                 - The next service is due a year after the last row with “Service”.\n\
                 - A new row needs `day` and `work`. The invoice comes a week later, so leave `cost` empty until then.";
    let newest = "insert into boiler_services (day, done_by, work, cost, paid, booked) values \
                  ('2026-10-14', 'Rune, Oslo Varme', 'Service', 2290, false, 'Online')";
    let memo = result.to_lowercase().split_once("serviced the boiler").and_then(|(before, _)| {
        let (_, id) = before.rsplit_once("id ")?;
        Some(id.get(..36)?.to_owned())
    });
    let sources: Vec<Value> =
        memo.into_iter().map(|id| json!({ "id": id, "quote": "serviced the boiler on 14 October 2026" })).collect();
    match turn {
        0 => Say {
            thinking: "Nothing keeps track of this yet, so I create a table for the services and one for the pressure.",
            calls: vec![(
                "change_data",
                json!({ "database": "home", "summary": "Keep track of the boiler", "statements": tables }),
            )],
            ..Say::default()
        },
        1 => Say { calls: vec![("search", json!({ "query": "Oslo Varme serviced the boiler" }))], ..Say::default() },
        2 => Say {
            calls: vec![(
                "change_data",
                json!({
                    "database": "home", "summary": "Add the service of October", "statements": [newest],
                    "sources": sources,
                }),
            )],
            ..Say::default()
        },
        3 => Say {
            calls: vec![(
                "write_page",
                json!({
                    "name": "Boiler services", "when_using": "table/boiler_services", "how_to": notes,
                    "visible_to": "home", "why": "Noted how the table is used",
                }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "I now keep track of every service of the boiler and of its pressure. Tell me when someone has serviced \
                it, or what the needle shows.",
            ..Say::default()
        },
    }
}

/// Puts a few things on the list that everybody at home shares.
fn shopping(turn: usize) -> Say {
    let add = "insert into to_dos (list, name)
        select list.id, thing from (select id from to_do_lists where kind = 'shopping' order by id limit 1) list,
            unnest(array['Rye bread', 'Clementines', 'Light bulbs for the hall']) thing
        where not exists (select from to_dos known where known.list = list.id and known.name = thing)
        returning name";
    match turn {
        0 => Say {
            thinking: "There is a shopping list in To-do, so I add to that one.",
            calls: vec![(
                "change_data",
                json!({ "database": "home", "summary": "Add to the shopping list", "statements": [add] }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "I added rye bread, clementines and light bulbs for the hall to the shopping list in To-do.",
            ..Say::default()
        },
    }
}

fn drivers() -> Build {
    Build {
        thinking: "The calendar has no driver for events, so I add a field to every event.",
        first: "Events don't have a driver yet. I'll add that.",
        keeps: "Keep track of who drives",
        tables: &[
            "create table if not exists drives (id uuid primary key references entities on delete cascade, who uuid \
             references entities on delete set null, seats int)",
            "comment on table drives is 'Who drives to an event, and how many seats are free'",
            "insert into drives (id, who, seats) select e.id, (select p.id from people p join entities n using (id) \
             where n.name like 'Alice%'), 2 from events join entities e using (id) where e.name ilike '%dentist%' or \
             e.name ilike '%football%' on conflict do nothing",
        ],
        screen: json!({
            "name": "Driver", "place": "home", "icon": "car", "why": "Added a driver and free seats to events",
            "about": "Who drives to an event",
            "code": include_str!("screens/driver.js"),
        }),
        last: "Every event now has a driver and free seats. Open an event to choose who drives. Everyone at home sees it.",
    }
}

fn sizes() -> Build {
    Build {
        thinking: "Sizes belong on the page of each person, so they can be edited right there.",
        first: "I'll add sizes to the page of each person.",
        keeps: "Keep track of sizes",
        tables: &[
            "create table if not exists sizes (id uuid primary key references entities on delete cascade, shoes text, \
             clothes text, note text)",
            "comment on table sizes is 'What size of shoes and clothes somebody wears'",
            "insert into sizes (id, shoes, clothes, note) select id, case when e.name like 'Leo%' then '29' else '37' end, \
             case when e.name like 'Leo%' then '122' else 'S' end, 'Buy a size up for winter' from people join entities e \
             using (id) where e.name like 'Leo%' or e.name like 'Emma%' on conflict do nothing",
        ],
        screen: json!({
            "name": "Sizes", "place": "home", "icon": "shirt", "why": "Added sizes to the page of each person",
            "about": "The sizes that somebody wears",
            "code": include_str!("screens/sizes.js"),
        }),
        last: "The page of each person now has sizes. Changes are saved automatically, and everyone at home sees them.",
    }
}

/// Something beside a whole page of the app.
fn beside_the_calendar() -> Build {
    Build {
        thinking: "They want to see the shopping list while they plan the week.",
        first: "I'll put the shopping list next to the calendar.",
        keeps: "",
        tables: &[],
        screen: json!({
            "name": "Shopping next to the calendar", "place": "home", "icon": "basket",
            "why": "Added the shopping list next to the calendar", "about": "What is left to buy, beside the calendar",
            "code": include_str!("screens/beside.js"),
        }),
        last: "The shopping list is now next to the calendar.",
    }
}

/// Another page in the place of one of the app.
fn notice_board() -> Build {
    Build {
        thinking: "They want something simpler than posts.",
        first: "I'll make a notice board and show it instead of Posts.",
        keeps: "Keep notices",
        tables: &[
            "create table if not exists notices (id uuid primary key default uuidv7(), text text not null, pinned \
             boolean not null default false)",
            "comment on table notices is 'Short notices for everyone at home'",
            "insert into notices (text, pinned) values ('The code for the bike shed has changed', true), ('Leftovers in \
             the fridge until Friday', false)",
        ],
        screen: json!({
            "name": "Notice board", "place": "home", "icon": "pin", "why": "Replaced Posts with a notice board",
            "about": "Short notices for everyone at home",
            "code": include_str!("screens/board.js"),
        }),
        last: "Posts now shows a notice board. To get Posts back, select Undo in Settings > Customize.",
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
            select l.id from to_do_lists l join entities e using (id) left join events on events.id = l.event
            where l.kind = 'packing' and ('{trip}' = '' or lower(e.name) = '{trip}') and coalesce(events.ends::date, l.ends, current_date) >= current_date
            order by coalesce(events.starts::date, l.starts) nulls last limit 1
        )
        insert into to_dos (list, name)
        select trip.id, thing from trip, unnest(array['Toothbrushes', 'Phone chargers', 'Rain jackets', 'Water bottles', 'Something to read']) thing
        where not exists (select from to_dos known where known.list = trip.id and known.name = thing)
        returning name"
    );
    match turn {
        0 => Say {
            thinking: "Checking the trip and earlier packing lists.",
            calls: vec![(
                "query",
                json!({
                    "database": database,
                    "sql": "select e.name as trip, i.name, i.done_at from to_dos i join to_do_lists l on l.id = i.list \
                            join entities e on e.id = l.id where l.kind = 'packing'"
                }),
            )],
            ..Say::default()
        },
        1 => Say {
            calls: vec![(
                "change_data",
                json!({ "database": database, "summary": "Add what is packed for every trip", "statements": [add] }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "I added five things that you pack for every trip: toothbrushes, phone chargers, rain jackets, \
                   water bottles and something to read.",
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
    let orders = json!([{ "devices": ["Movie night"], "do": "run" }]);
    match (is_order, turn) {
        (false, _) => piece("They can set it up themselves if I show them the room.", FILM, "Living room", FILM_CODE),
        (true, 0) => Say {
            calls: vec![("use_devices", json!({ "what": "Setting up the living room", "orders": orders }))],
            ..Say::default()
        },
        (true, _) => Say { text: "Done. The lights are dimmed and the blinds are closed.", ..Say::default() },
    }
}

fn weekend(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "Checking who is at home and what's already planned.",
            calls: vec![
                (
                    "query",
                    json!({ "database": "home", "sql": "select e.name, p.birthday from people p join entities e using \
                                                        (id)" }),
                ),
                ("search", json!({ "query": "things the family likes to do at the weekend" })),
            ],
            ..Say::default()
        },
        _ => piece("", WEEKEND, "Weekend", WEEKEND_CODE),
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
            "Yes, until 14 March 2028. You bought it on 14 March 2025, and the receipt gives a three-year warranty:",
            "The receipt",
            &format!("photos([\"{id}\"])"),
        ),
        None => Say {
            text: "I can't find a receipt for it. If you have it, take a photo and I'll save it.",
            ..Say::default()
        },
    }
}

/// Has helpers, whose work can be looked at.
fn holiday(turn: usize) -> Say {
    let help = |way: &str| {
        let task = format!(
            "Find every departure of the {way} to Bergen on the 10th of July, and say which one suits a family with \
             children best."
        );
        ("delegate", json!({ "title": format!("The {way}"), "task": task }))
    };
    match turn {
        0 => Say {
            thinking: "Two things to compare that don't depend on each other. Two helpers can work on them at the \
                       same time.",
            text: "I'll compare both.",
            calls: vec![help("train"), help("ferry")],
            ..Say::default()
        },
        1 => Say { text: "Both searches are running. I'll reply when they're done.", ..Say::default() },
        2 => Say { text: "The first result is in. Waiting for the second.", ..Say::default() },
        _ => Say {
            text: "Take the train at 08:25. You arrive before dinner, and it has a carriage with a play area. The \
                   ferry only leaves in the evening.",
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
            thinking: "Checking the timetable.",
            calls: vec![("query", json!({ "database": "home", "sql": sql }))],
            ..Say::default()
        },
        _ => Say { text: "The 08:25 suits best. It has a family carriage.", ..Say::default() },
    }
}

fn birthday(turn: usize) -> Say {
    match turn {
        0 => Say {
            text: "One question first.",
            calls: vec![(
                "ask_person",
                json!({
                    "question": "What kind of party would be best?",
                    "choices": ["Swimming with friends", "A treasure hunt at home", "Just the family"]
                }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "OK. I'll remind you three weeks before, in time for the invitations. Should I write them?",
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
            thinking: "They want regular work without asking for it each time. I plan it and save what I need.",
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
                    "write_page",
                    json!({
                        "name": "Weekly plan",
                        "about": { "text": "How to put together the plan for the week" },
                        "how_to": "1. Read the calendar of the coming week and look for days with little time.\n2. \
                                 Check the weather before planning anything in the garden.\n3. Keep it to three lines.",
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
                    "Check the calendar, the weather and the open chores, and send Bob three lines about the day.",
                    json!({ "cron": "0 7 * * MON-FRI" }),
                ),
                plan(
                    "Water the plants",
                    "Remind everyone who is at home, unless it rained during the night.",
                    json!({ "cron": "30 18 * * TUE,SAT" }),
                ),
                (
                    "create_schedule",
                    json!({
                        "title": "New wishes",
                        "instructions": "Tell Bob when someone at home has a new wish.",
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
                    "text": "−4 °C is forecast, and the lemon tree is still outside. Bring it in this evening."
                }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "Done. You get a plan for the day every weekday at 7:00, and I remind you to water the plants on \
                   Tuesdays and Saturdays.",
            ..Say::default()
        },
    }
}

/// Only works when the person has picked a folder.
fn folder(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "Checking the files.",
            calls: vec![("list_files", json!({ "depth": 2 }))],
            ..Say::default()
        },
        1 => Say {
            text: "Writing the overview.",
            calls: vec![(
                "write_file",
                json!({ "path": "overview.md", "text": "# What is in here\n\nA few files about the garden.\n" }),
            )],
            ..Say::default()
        },
        2 => Say {
            calls: vec![("run_command", json!({ "command": "ls -la", "purpose": "To check that the file is there." }))],
            ..Say::default()
        },
        _ => Say { text: "I created overview.md in your folder.", ..Say::default() },
    }
}

fn secret(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "This is private, so I look in Bob's private data.",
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
        _ => Say { text: "OK, I won't add it.", ..Say::default() },
    }
}

const HELLO: &str = "I'm a test AI, so you can try the app without an account. I only know a few answers, but \
                     everything I create really appears in your hub.\n\nTry one of these:\n\n- A page: *Make a page \
                     for our game nights*\n- A list: *What should we pack for our next trip?*\n- A chart: *How much \
                     electricity do we use?*\n- An event: *When is Leo's dentist appointment?*\n- A plan with \
                     choices: *What should we do this weekend?*\n- A diagram: *The boiler hums. What should I \
                     check?*\n- Formulas: *How is the payment of our loan worked out?*\n- Helpers: *Should we take \
                     the train or the ferry on our holiday?*\n- Photos: *Show me some photos*\n- A question for \
                     you: *Plan Leo's birthday*\n- An email: *Tell Erik that I sell the boat*\n- A permission \
                     request: *Share my secret*";

const BOILER: &str = r#"The usual causes are air in the pipes or low pressure. Check them in this order:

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

const LOAN: &str = r#"The bank uses a fixed payment: you pay the same amount every month, and the interest part gets smaller. With the loan \(L\), the monthly rate \(r\) and \(n\) months it is

$$M = L \cdot \frac{r(1+r)^n}{(1+r)^n - 1}$$

For 3 000 000 kr at 5.1 % a year over 25 years, \(r = \frac{0.051}{12} = 0.00425\) and \(n = 25 \times 12 = 300\):

\[
\begin{aligned}
M &= 3\,000\,000 \cdot \frac{0.00425 \cdot 1.00425^{300}}{1.00425^{300} - 1} \\
  &\approx 17\,713 \text{ kr}
\end{aligned}
\]

One more thing: a fee of $5 and another of $10 are not formulas."#;

const WEEKEND: &str = "Everyone is at home this weekend, and it gets dark at about three. I suggest going outside on Saturday \
    and baking on Sunday. Your plans so far, with two suggestions:";

const WEEKEND_CODE: &str = r#"
function view() {
    const saturday = add_days(today, (6 - new Date(today).getUTCDay() + 7) % 7);
    return [
        agenda(saturday, add_days(saturday, 1)),
        list([
            { title: "Take the sledges up the hill", text: "Pack cocoa and buns", icon: "mountain", color: "blue", end: "13:00" },
            { title: "Bake with Rose", text: "Leo does the icing", icon: "cookie", color: "orange", end: "Sunday" },
        ], { title: "Suggestions" }),
        row(button("Add both to the calendar", ask("Add both to the calendar"), { primary: true }),
            button("Other suggestions", ask("Show me other suggestions"))),
    ];
}"#;

const FILM: &str = "I can dim the lamps and close the blinds, or you can set everything up here:";

const FILM_CODE: &str = r#"[
    devices({ room: "Living room" }),
    row(button("Movie night", ask("Turn on Movie night"), { primary: true, icon: "tv" })),
]"#;

const ELECTRICITY: &str = "Heating went up when it got cold, as every year. You can save most on the car, because it charges \
    when electricity is most expensive.";

const ELECTRICITY_CODE: &str = r#"[
    grid([stat("December so far", "1 140 kWh", { icon: "energy", color: "yellow" }),
          stat("Same days last year", "1 235 kWh", { note: "8% less now", icon: "loss", color: "green" })]),
    chart("bar", ["Jul", "Aug", "Sep", "Oct", "Nov", "Dec"], [
        { name: "Heating", values: [120, 140, 380, 720, 1050, 780] },
        { name: "Car", values: [310, 290, 330, 340, 360, 240] },
        { name: "Other", values: [260, 270, 280, 300, 320, 120] },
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
