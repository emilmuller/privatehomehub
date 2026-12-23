//! A model that only pretends. It lets the AI of the test home do real things, such as making a shopping list, without
//! an account anywhere. What it says is written down here and depends on words in the question.

use std::{convert::Infallible, time::Duration};

use axum::{
    Json, Router,
    response::sse::{Event, KeepAlive, Sse},
    routing::{get, post},
};
use futures::Stream;
use hub_client::{
    Session,
    protocol::ai::{AiModel, AiProtocol, AiProvider, AiSettings, ConversationState, NewConversation},
};
use serde_json::{Value, json};

/// Always the same, because the hub remembers where its AI is.
const ADDRESS: &str = "127.0.0.1:47640";

/// Of the model and of its provider.
pub const NAME: &str = "Pretend";

/// One answer of the model.
#[derive(Default)]
struct Say {
    thinking: &'static str,
    text: &'static str,
    calls: Vec<(&'static str, Value)>,
}

/// Runs for as long as the test home does.
pub async fn start() -> anyhow::Result<()> {
    let listener = match tokio::net::TcpListener::bind(ADDRESS).await {
        Ok(listener) => listener,
        // Another test home runs on this computer, and its model does the same.
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(answer))
        .route("/v1/models", get(async || Json(json!({ "data": [{ "id": "pretend" }, { "id": "pretend-quick" }] }))));
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(())
}

/// Makes the hub use it.
pub async fn connect(owner: &Session) -> anyhow::Result<()> {
    let ai = owner.ai();
    let provider = AiProvider {
        name: NAME.into(),
        protocol: AiProtocol::OpenAiChat,
        address: Some(format!("http://{ADDRESS}/v1")),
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
    };
    // A real one from last time stays, because only the hub still knows its key.
    let mut settings = ai.settings().await?;
    settings.providers.retain(|other| other.name != NAME);
    settings.models.retain(|other| other.name != NAME);
    settings.providers.push(provider);
    settings.models.insert(0, model);
    let small_model = Some(NAME.into());
    ai.change_settings(&AiSettings { small_model, ..settings }).await?;
    Ok(())
}

/// Has a few conversations, so that there is something to look at.
pub async fn move_in(owner: &Session) -> anyhow::Result<()> {
    let ai = owner.ai();
    for question in [
        "What can you do for us?",
        "Can you keep an eye on a few things for me?",
        "Where does our money go?",
        "Can we see who does what at home?",
        "What should we do this weekend?",
        "Make a shopping list for the family",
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

async fn answer(Json(request): Json<Value>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let say = decide(request["messages"].as_array().map_or(&[], Vec::as_slice));
    let stream = async_stream::stream! {
        let chunk = |delta: Value| Ok(Event::default().data(json!({ "choices": [{ "delta": delta }] }).to_string()));
        for words in few_words(say.thinking) {
            yield chunk(json!({ "reasoning_content": words }));
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        for words in few_words(say.text) {
            yield chunk(json!({ "content": words }));
            tokio::time::sleep(Duration::from_millis(70)).await;
        }
        for (index, (name, input)) in say.calls.iter().enumerate() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let id = format!("call_{}_{index}", jiff::Timestamp::now().as_nanosecond());
            let function = json!({ "name": name, "arguments": input.to_string() });
            yield chunk(json!({ "tool_calls": [{ "index": index, "id": id, "function": function }] }));
        }
        let end = json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] });
        yield Ok(Event::default().data(end.to_string()));
    };
    Sse::new(stream).keep_alive(KeepAlive::default())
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
    let is_person = |message: &&Value| message["role"] == "user" && !text(message).starts_with("[For you to know");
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
        let is_for_me = ["dentist", "shopping list", "remind"].iter().any(|word| last.contains(word));
        return Say { text: if is_for_me { "speak" } else { "quiet" }, ..Say::default() };
    }
    if is_told("Here you are a member of a chat") {
        return in_a_chat(last, turn);
    }
    if about("write its title") {
        let text = match () {
            () if about("can you do") => "What the AI can do",
            () if about("this weekend") => "Ideas for the weekend",
            () if about("birthday") => "Planning a birthday",
            () if about("shopping") => "Shopping list for everyone",
            () if about("who does what") => "A board for the chores",
            () if about("keep an eye") => "Things to keep an eye on",
            () if about("folder") => "Notes from the folder",
            () if about("money go") => "Where the money goes",
            () => "A little chat",
        };
        return Say { text, ..Say::default() };
    }
    if about("shopping") {
        return shopping().turn(turn);
    }
    if about("who does what") {
        return chores().turn(turn);
    }
    if about("money go") {
        return money().turn(turn);
    }
    if about("keep an eye") {
        return keep_an_eye(turn);
    }
    if about("folder") {
        return folder(turn);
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
    let sql = "select title, starts_at from events where title ilike '%dentist%'";
    match turn {
        0 if about("dentist") => {
            Say { calls: vec![("query", json!({ "database": "home", "sql": sql }))], ..Say::default() }
        }
        _ if about("dentist") => {
            Say { text: "Leo is at the dentist on **Wednesday** from 14:15 to 15:00.", ..Say::default() }
        }
        _ if about("shopping list") => shopping().turn(turn),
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
                   screen, so that they can tick things off in the shop.",
        first: "There is no shopping list yet, so I'll build one.",
        tables: &[
            "create table if not exists shopping (id uuid primary key default uuidv7(), name text not null, amount text, shop text not null default 'Market', buyer uuid references people on delete set null, done boolean not null default false, done_at timestamptz, created_at timestamptz not null default clock_timestamp())",
            "comment on table shopping is 'What the family wants to buy.'",
            "insert into shopping (name, amount, shop, buyer) values ('Candles', 'Two boxes', 'Market', null), ('Cough syrup', null, 'Pharmacy', (select id from entities where kind = 'person' and name like 'Bob%' limit 1)), ('Oranges', '2 kg', 'Market', null), ('Rye bread', null, 'Bakery', (select id from entities where kind = 'person' and name like 'Emma%' limit 1)), ('Milk', '3 litres', 'Market', (select id from entities where kind = 'person' and name like 'Alice%' limit 1))",
            "insert into shopping (name, done, done_at) values ('Coffee', true, now()), ('Butter', true, now())",
        ],
        screen: json!({
            "name": "Shopping", "place": "home", "icon": "shopping-basket", "why": "A shopping list for everybody",
            "about": "What the family wants to buy",
            "code": include_str!("screens/shopping.js"),
            "trials": [{ "action": "add", "input": { "name": "Apples" } }]
        }),
        last: "Your family has a **shopping list** now. Everybody at home sees it in their app, and when somebody \
               ticks something off in the shop, it disappears for all of you at once.\n\n\
               I started it with a few things. You can also just tell me when something runs out.",
    }
}

fn chores() -> Build {
    Build {
        thinking: "Things that wander from not done to done, and people who do them. That is a board.",
        first: "I'll make a board, so that everybody sees who does what.",
        tables: &[
            "create table if not exists chores (id uuid primary key default uuidv7(), name text not null, state text not null default 'todo', who uuid references people on delete set null, due date, minutes int)",
            "comment on table chores is 'Who does what at home this week. state is todo, doing or done.'",
            "insert into chores (name, state, who, due, minutes) select v.name, v.state, (select id from entities e where e.kind = 'person' and e.name like v.who || '%' limit 1), current_date + v.days, v.minutes from (values ('Wrap the presents', 'todo', 'Alice', 1, 40), ('Take out the bins', 'todo', 'Leo', 0, 5), ('Water the plants', 'todo', 'Emma', 3, 10), ('Fix the hall lamp', 'doing', 'Bob', 2, 30), ('Bake ginger biscuits', 'doing', 'Rose', 1, 90), ('Clean the oven', 'done', 'Bob', 0, 45), ('Sort the recycling', 'done', 'Emma', 0, 15)) as v (name, state, who, days, minutes)",
        ],
        screen: json!({
            "name": "Chores", "place": "home", "icon": "list-checks", "why": "A board for the chores",
            "about": "Who does what at home",
            "code": include_str!("screens/chores.js")
        }),
        last: "The **chores** are on a board now. Drag one to the right when you start it, and once more when it is \
               done. I put this week's in already.",
    }
}

fn money() -> Build {
    Build {
        thinking: "They want to see at a glance where the money goes. The amounts are there, so it needs charts.",
        first: "Let me put the numbers together.",
        tables: &[
            "create table if not exists spending (month date not null, kind text not null, amount numeric not null, primary key (month, kind))",
            "comment on table spending is 'What the household spent in each month, by kind, in kroner.'",
            "insert into spending select date_trunc('month', current_date)::date - (m || ' months')::interval, k.kind, round((k.base * (1 + 0.22 * sin(m * 1.7 + k.turn)))::numeric, -1) from generate_series(0, 7) m, (values ('Home', 9200, 0), ('Food', 6100, 1), ('Fun', 2300, 2), ('Travel', 3100, 4), ('Clothes', 1400, 5)) as k (kind, base, turn)",
        ],
        screen: json!({
            "name": "Money", "place": "home", "icon": "wallet", "why": "An overview of what the family spends",
            "about": "Where the money goes",
            "code": include_str!("screens/money.js")
        }),
        last: "There is an overview of your **money** in the app now. Most of it goes into the home, and food comes \
               second. Under *Over time* you see how it changed.",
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
                ("recall", json!({ "query": "things the family likes to do at the weekend" })),
            ],
            ..Say::default()
        },
        _ => Say { text: WEEKEND, ..Say::default() },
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
    let page = |name: &str, about: &str, kind: &str, shared: bool, text: &str| {
        let page = json!({
            "name": name, "about": about, "kind": kind, "shared": shared, "text": text, "why": "Learned while planning"
        });
        ("save_page", page)
    };
    match turn {
        0 => Say {
            thinking: "They want me to look after things without being asked. I plan that and write down what I need.",
            calls: vec![
                ("remember", json!({ "text": "Bob drinks his coffee black and is not to be disturbed before 7." })),
                ("remember", json!({ "text": "Emma is allergic to nuts." })),
                page(
                    "garden",
                    "What grows in the garden and what it needs",
                    "knowledge",
                    true,
                    "The garden faces south. Alice looks after the beds, [[Bob Berg|Bob]] mows.\n\n\
                     | Plant | Water | Good to know |\n| --- | --- | --- |\n\
                     | Tomatoes | Every morning | In the greenhouse until June |\n\
                     | Roses | Twice a week | Cut back in March |\n| Mint | When dry | Stays in its pot |\n\n\
                     What to do each week is in [[weekly plan]].",
                ),
                page(
                    "weekly plan",
                    "How to put together the plan for the week",
                    "skill",
                    false,
                    "1. Read the calendar of the coming week and look for days with little time.\n\
                     2. Look at the weather before planning anything in the [[garden]].\n\
                     3. Three lines are enough. Bob reads it with his first coffee.",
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
                        "title": "Something runs out",
                        "instructions": "Tell Bob when something that he usually buys was added to the shopping list.",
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
    - *Make a shopping list for the family*, to see me build something\n\
    - *Can we see who does what at home?*, for a board\n\
    - *Where does our money go?*, for some charts\n\
    - *What should we do this weekend?*, for a longer answer\n\
    - *Plan Leo's birthday*, and I'll ask you a question\n\
    - *Share my secret*, and I'll need your permission";

const WEEKEND: &str = "It's just before Christmas, and everybody is at home. Here is a weekend that has something for \
    each of you.\n\n\
    ## Saturday\n\n\
    Start slowly. In the afternoon the light is lovely until about three, so that's the time to **go outside**:\n\n\
    1. Pack cocoa and buns\n2. Take the sledges up the hill\n3. Be home before it gets dark\n\n\
    ## Sunday\n\n\
    A baking day. Rose knows the best recipe, and Leo can do the icing.\n\n\
    | Who | What they get to do | When |\n|---|---|---|\n\
    | Emma | Chooses the music | All day |\n| Leo | Icing and sprinkles | 13:00 |\n| Rose | The secret recipe | 11:00 |\n| Alice | Nothing at all | 14:00 |\n\n\
    > You said last year that you wanted fewer plans and more time. This leaves both evenings free.\n\n\
    Shall I put it in the calendar?";

const LONG: &str = "Here is how the hub finds the next full moon. It is a small calculation:\n\n\
    ```rust\nfn next_full_moon(after: Date) -> Date {\n    let days = (after - KNOWN_FULL_MOON).get_days() as f64;\n    \
    let rounds = (days / MONTH).ceil();\n    KNOWN_FULL_MOON + ((rounds * MONTH).round() as i64).days()\n}\n```\n\n\
    `MONTH` is 29.530588 days, the average time from one full moon to the next. The real time varies by a few hours, \
    because the moon's path is not a circle.\n\n\
    ### What that means\n\n\
    - The day is almost always right\n- The hour is not, so I don't show it\n- For eclipses you need a better \
    calculation, such as [the one by Jean Meeus](https://en.wikipedia.org/wiki/Astronomical_Algorithms)\n\n\
    If you want, I can put every full moon of next year in the calendar.";
