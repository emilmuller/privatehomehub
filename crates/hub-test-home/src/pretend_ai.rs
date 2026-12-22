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

/// One answer of the model.
#[derive(Default)]
struct Say {
    thinking: &'static str,
    text: &'static str,
    calls: Vec<(&'static str, Value)>,
}

/// Runs for as long as the test home does.
pub async fn start() -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(ADDRESS).await?;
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
        name: "Pretend".into(),
        protocol: AiProtocol::OpenAiChat,
        address: Some(format!("http://{ADDRESS}/v1")),
        key: None,
        has_key: false,
    };
    let model = AiModel {
        name: "Pretend".into(),
        provider: "Pretend".into(),
        model: "pretend".into(),
        context_window: 200_000,
        max_output: 8_000,
        effort: Default::default(),
        web_search: false,
    };
    ai.change_settings(&AiSettings { providers: vec![provider], models: vec![model], ..Default::default() }).await?;
    Ok(())
}

/// Has a few conversations, so that there is something to look at.
pub async fn move_in(owner: &Session) -> anyhow::Result<()> {
    let ai = owner.ai();
    for question in
        ["What can you do for us?", "Make a shopping list for the family", "What should we do this weekend?"]
    {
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
            () => "A little chat",
        };
        return Say { text, ..Say::default() };
    }
    if about("shopping") {
        return shopping(turn);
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
        _ if about("shopping list") => shopping(turn),
        _ if about("remind") => Say { text: "I will. You'll hear from me here.", ..Say::default() },
        _ => Say {
            text: "I'm only pretending to be an AI here. Ask me when Leo's dentist appointment is, or to make a \
                   shopping list.",
            ..Say::default()
        },
    }
}

fn shopping(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "They want a list everybody at home can use. There is no such table yet, so I make one, and \
                       connect every item to who added it.",
            calls: vec![("describe_data", json!({ "database": "home" }))],
            ..Say::default()
        },
        1 => Say {
            text: "There is no shopping list yet, so I'll make one.",
            calls: vec![(
                "change_data",
                json!({
                    "database": "home",
                    "summary": "Make a shopping list with the first few things on it",
                    "statements": [
                        "create table if not exists shopping_items (id uuid primary key references entities on delete cascade, amount text, bought_at timestamptz)",
                        "comment on table shopping_items is 'What the family wants to buy. The name is in entities.'",
                        "with item as (insert into entities (kind, name) values ('shopping item', 'Milk'), ('shopping item', 'Bread'), ('shopping item', 'Apples') returning id) insert into shopping_items (id) select id from item"
                    ]
                }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "Your family has a **shopping list** now, and everybody at home can see it. I started it with:\n\n\
                   - Milk\n- Bread\n- Apples\n\n\
                   Just tell me when something runs out, or ask me what is on the list when you are in the shop.",
            ..Say::default()
        },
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
