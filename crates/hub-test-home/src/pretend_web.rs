//! A web that only pretends: a model that searches it, and a shop to try the browser of the assistant with. So all that
//! the app shows of a search can be looked at without paying for one.

use std::{convert::Infallible, net::SocketAddr, sync::OnceLock, time::Duration};

use axum::{
    Json, Router,
    extract::Query,
    http::{HeaderMap, header},
    response::{
        Html, IntoResponse, Redirect, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use futures::Stream;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::pretend_ai::{Say, pause};

/// Of the model that searches.
pub const MODEL: &str = "pretend-search";

/// Where the shop is.
static SHOP: OnceLock<String> = OnceLock::new();

pub fn router(address: SocketAddr) -> Router {
    SHOP.get_or_init(|| format!("http://{address}/shop"));
    Router::new()
        .route("/v1/messages", post(search))
        .route("/shop", get(shop))
        .route("/shop/basket", get(basket))
        .route("/shop/checkout", get(checkout))
        .route("/shop/sign-in", get(sign_in).post(signed_in))
        .route("/shop/order", post(ordered))
}

/// What it finds, whatever it looks for: address, title, age and what the page says.
const FOUND: [(&str, &str, &str, &str); 6] = [
    (
        "https://www.kinderwagen-direct.example/bugaboo-butterfly-2",
        "Bugaboo Butterfly 2 complete travel stroller",
        "December 19, 2026",
        "Bugaboo Butterfly 2 complete, midnight black. €479.00 incl. VAT, in stock, delivery in 2–3 days.",
    ),
    (
        "https://www.babyhuset.example/reisevogn/bugaboo-butterfly-2",
        "Bugaboo Butterfly 2 reisevogn – Babyhuset",
        "December 22, 2026",
        "Bugaboo Butterfly 2, førpris 5 799 kr, nå 4 999 kr. Tilbudet gjelder til 31. desember.",
    ),
    (
        "https://www.strollertests.example/2026/best-travel-strollers",
        "The best travel strollers of 2026, tested on 14 flights",
        "October 6, 2026",
        "At 7.3 kg the Butterfly 2 folds in one second and fits the overhead bins of most airlines.",
    ),
    ("https://www.prisjakt.example/product/9120042", "Bugaboo Butterfly 2 – compare prices", "December 24, 2026", ""),
    ("https://forum.smallkids.example/t/butterfly-1-or-2/88120", "Butterfly 1 or 2? What changed", "March 2, 2026", ""),
    ("https://www.bugaboo.example/no-no/butterfly-2", "Butterfly 2 – lightweight stroller | Bugaboo", "", ""),
];

/// Answers as Claude does when it searches the web by itself.
async fn search(Json(request): Json<Value>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let asked = request["messages"].to_string().len() as u64 / 4 + 900;
    let stream = async_stream::stream! {
        let usage = |output: u64, searches: u64| json!({
            "input_tokens": asked + searches * 6_200, "output_tokens": output, "cache_read_input_tokens": 0,
            "cache_creation_input_tokens": 0, "server_tool_use": { "web_search_requests": searches, "web_fetch_requests": 0 },
        });
        let message = json!({
            "id": "msg_pretend", "type": "message", "role": "assistant", "model": MODEL, "content": [],
            "stop_reason": null, "stop_sequence": null, "usage": usage(1, 0),
        });
        yield event("message_start", json!({ "message": message }));
        let mut index = 0;
        for (number, query) in ["Bugaboo Butterfly 2 price", "Bugaboo Butterfly 2 pris tilbud desember 2026"].iter().enumerate() {
            let id = format!("srvtoolu_{number}");
            let block = json!({ "type": "server_tool_use", "id": id, "name": "web_search", "input": {} });
            let input = json!({ "type": "input_json_delta", "partial_json": json!({ "query": query }).to_string() });
            for event in whole(&mut index, block, vec![input]) {
                yield event;
                pause(250).await;
            }
            pause(2_200).await;
            let pages: Vec<_> = FOUND.iter().skip(number * 3).take(3).map(|(address, title, age, _)| json!({
                "type": "web_search_result", "url": address, "title": title, "encrypted_content": "pretend",
                "page_age": (!age.is_empty()).then_some(age),
            })).collect();
            let block = json!({ "type": "web_search_tool_result", "tool_use_id": id, "content": pages });
            for event in whole(&mut index, block, vec![]) {
                yield event;
            }
            pause(600).await;
        }
        for (text, from) in [
            ("The Bugaboo Butterfly 2 costs ", None),
            ("€479 at Kinderwagen Direct", Some(0)),
            (" and ", None),
            ("4 999 kr at Babyhuset until 31 December, down from 5 799 kr", Some(1)),
            (". ", None),
            ("It weighs 7.3 kg and fits the overhead bins of most airlines", Some(2)),
            (".", None),
        ] {
            let cited = from.map(|from: usize| {
                let (address, title, _, quote) = FOUND[from];
                json!({ "type": "citations_delta", "citation": {
                    "type": "web_search_result_location", "url": address, "title": title, "cited_text": quote,
                    "encrypted_index": "pretend",
                } })
            });
            let deltas = cited.into_iter().chain([json!({ "type": "text_delta", "text": text })]).collect();
            for event in whole(&mut index, json!({ "type": "text", "text": "" }), deltas) {
                yield event;
                pause(40).await;
            }
        }
        yield event("message_delta", json!({
            "delta": { "stop_reason": "end_turn", "stop_sequence": null }, "usage": usage(214, 2),
        }));
        yield event("message_stop", json!({}));
    };
    Sse::new(stream).keep_alive(KeepAlive::default())
}

type Sent = Result<Event, Infallible>;

fn event(kind: &str, mut data: Value) -> Sent {
    data["type"] = json!(kind);
    Ok(Event::default().event(kind).data(data.to_string()))
}

/// The events of one block of an answer, from its beginning to its end.
fn whole(index: &mut usize, block: Value, deltas: Vec<Value>) -> Vec<Sent> {
    let at = std::mem::replace(index, *index + 1);
    let begin = event("content_block_start", json!({ "index": at, "content_block": block }));
    let deltas = deltas.into_iter().map(|delta| event("content_block_delta", json!({ "index": at, "delta": delta })));
    let end = event("content_block_stop", json!({ "index": at }));
    [begin].into_iter().chain(deltas).chain([end]).collect()
}

/// How a conversation about it goes on.
pub fn stroller(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "They probably mean the Bugaboo Butterfly 2. Prices change, so I'll look it up.",
            calls: vec![(
                "search_web",
                json!({ "question": "How much does the Bugaboo Butterfly 2 travel stroller cost? Current prices in Norway \
                                     and the EU, including offers, and what it weighs." }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "The **Bugaboo Butterfly 2** costs about **4 999 kr** right now:\n\n\
                   - 4 999 kr at [Babyhuset](https://www.babyhuset.example/reisevogn/bugaboo-butterfly-2) until 31 \
                   December, down from 5 799 kr\n\
                   - €479 at [Kinderwagen Direct](https://www.kinderwagen-direct.example/bugaboo-butterfly-2)\n\n\
                   It weighs 7.3 kg and [fits the overhead bins of most \
                   airlines](https://www.strollertests.example/2026/best-travel-strollers).",
            ..Say::default()
        },
    }
}

/// The same with the browser, step by step.
pub fn in_the_shop(turn: usize) -> Say {
    let shop = SHOP.get().map_or("", String::as_str);
    match turn {
        0 => Say {
            thinking: "I'll open the shop and look for the stroller there.",
            calls: vec![("browser_open", json!({ "url": shop }))],
            ..Say::default()
        },
        1 => Say {
            calls: vec![(
                "browser_use",
                json!({ "purpose": "Searching the shop for the stroller",
                    "steps": [{ "type": { "into": 1, "text": "Butterfly 2" } }, { "click": 2 }] }),
            )],
            ..Say::default()
        },
        2 => Say {
            calls: vec![(
                "browser_use",
                json!({ "purpose": "Adding the stroller to the basket", "steps": [{ "click": 3 }] }),
            )],
            ..Say::default()
        },
        _ => Say {
            text: "The stroller is in the basket for 4 999 kr. I haven't ordered anything. Do you want to look at it first?",
            ..Say::default()
        },
    }
}

/// The same up to the order, for which they have to be signed in. How it goes on depends on what the page says by now.
pub fn order(last: Option<&str>) -> Say {
    let checkout = SHOP.get().map(|shop| format!("{shop}/checkout")).unwrap_or_default();
    let Some(last) = last else {
        return Say {
            thinking: "The stroller is in the basket already, so I'll go to the checkout.",
            calls: vec![("browser_open", json!({ "url": checkout }))],
            ..Say::default()
        };
    };
    // Every thing on a page has a number, such as [7 button: Place order].
    let number = |name: &str| -> Option<u32> {
        let (before, _) = last.split_once(&format!(" button: {name}]"))?;
        before.rsplit_once('[')?.1.parse().ok()
    };
    if let Some(button) = number("Place order") {
        let order = json!({ "step": { "click": button },
            "summary": "Order the Bugaboo Butterfly 2 from Babyhuset for 4 999 kr, delivered tomorrow between 10 and 12" });
        return Say { calls: vec![("browser_confirm", order)], ..Say::default() };
    }
    if number("Sign in").is_some() {
        return Say {
            text: "Babyhuset wants to know who's ordering.",
            calls: vec![(
                "visit_site",
                json!({ "site": checkout, "why": "Order the Bugaboo Butterfly 2 from your basket" }),
            )],
            ..Say::default()
        };
    }
    let text = match last.contains("Thank you") {
        true => "The stroller is ordered. It cost 4 999 kr and arrives tomorrow between 10 and 12.",
        false => "I haven't ordered anything. The stroller is still in your basket.",
    };
    Say { text, ..Say::default() }
}

const STYLE: &str = "<style>
    body { margin: 0; font: 17px system-ui, sans-serif; color: #1d2430; background: #f5f3ee }
    header { display: flex; gap: 24px; align-items: center; padding: 20px 48px; background: #fff; box-shadow: 0 1px #0001 }
    header b { font-size: 24px; color: #b5532d } form { flex: 1; display: flex; gap: 8px }
    input { flex: 1; padding: 12px 16px; font: inherit; border: 1px solid #ccc; border-radius: 10px }
    button, .add { padding: 12px 20px; font: inherit; color: #fff; background: #b5532d; border: 0; border-radius: 10px;
        text-decoration: none }
    main { display: grid; grid-template-columns: repeat(3, 1fr); gap: 24px; padding: 40px 48px }
    article { padding: 20px; background: #fff; border-radius: 16px; box-shadow: 0 2px 12px #0001 }
    .picture { height: 180px; margin-bottom: 16px; border-radius: 10px }
    p { margin: 6px 0 20px; color: #5a6372 }
    .narrow { display: block; max-width: 440px; margin: 0 auto } .narrow form { flex-direction: column; gap: 14px }
    .narrow input { flex: none } label { display: grid; gap: 6px; font-size: 15px }
</style>";

/// What the shop sells: name, price and the color that stands for its picture.
const SOLD: [(&str, &str, &str); 6] = [
    ("Bugaboo Butterfly 2", "4 999 kr", "#2f3b45"),
    ("Babyzen Yoyo 3", "5 490 kr", "#7c8f6a"),
    ("Joolz Aer+", "4 795 kr", "#a88f74"),
    ("Cybex Libelle", "1 999 kr", "#c56f5b"),
    ("Thule Spring", "3 499 kr", "#5577a0"),
    ("Stokke YOYO bag", "699 kr", "#8a6aa0"),
];

#[derive(Deserialize)]
struct Wanted {
    #[serde(default)]
    q: String,
}

async fn shop(Query(Wanted { q }): Query<Wanted>) -> Html<String> {
    // A real one takes a moment too.
    pause(400).await;
    let wanted = q.to_lowercase();
    let shown = SOLD.iter().filter(|(name, ..)| name.to_lowercase().contains(&wanted));
    let shown: String = shown
        .map(|(name, price, color)| {
            format!(
                "<article><div class=picture style='background:{color}'></div><b>{name}</b><p>{price}</p>\
                 <a class=add href='/shop/basket'>Add to basket</a></article>"
            )
        })
        .collect();
    Html(page("Babyhuset", &format!("<main>{shown}</main>")))
}

async fn basket() -> Html<String> {
    tokio::time::sleep(Duration::from_millis(200)).await;
    Html(page(
        "Your basket – Babyhuset",
        "<main><article><b>Bugaboo Butterfly 2</b><p>1 × 4 999 kr</p><a class=add href='/shop/checkout'>Go to \
         checkout</a></article></main>",
    ))
}

const CUSTOMER: &str = "customer=bob";

async fn checkout(headers: HeaderMap) -> Response {
    pause(200).await;
    let cookies = headers.get(header::COOKIE).and_then(|cookies| cookies.to_str().ok()).unwrap_or_default();
    if !cookies.contains(CUSTOMER) {
        return Redirect::to("/shop/sign-in").into_response();
    }
    let order = page(
        "Checkout – Babyhuset",
        "<main class=narrow><article><b>Bugaboo Butterfly 2</b><p>1 × 4 999 kr</p><b>Delivery</b><p>Tomorrow, 10:00 to \
         12:00</p><b>Payment</b><p>Your saved card ending in 4242</p><b>Total</b><p>4 999 kr</p>\
         <form method=post action='/shop/order'><button>Place order</button></form></article></main>",
    );
    Html(order).into_response()
}

async fn sign_in() -> Html<String> {
    Html(page(
        "Sign in – Babyhuset",
        "<main class=narrow><article><h2>Welcome back</h2><form method=post action='/shop/sign-in'>\
         <label>Email <input name=email type=email autocomplete=username autofocus></label>\
         <label>Password <input name=password type=password autocomplete=current-password></label>\
         <button>Sign in</button></form></article></main>",
    ))
}

/// Everybody is welcome, whatever they enter.
async fn signed_in() -> impl IntoResponse {
    let cookie = format!("{CUSTOMER}; Path=/shop; HttpOnly; Max-Age=31536000");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/shop/checkout"))
}

async fn ordered() -> Html<String> {
    pause(400).await;
    Html(page(
        "Thank you – Babyhuset",
        "<main class=narrow><article><h2>Thank you, Bob!</h2><p>Your order 20418 arrives tomorrow between 10:00 and \
         12:00.</p></article></main>",
    ))
}

fn page(title: &str, content: &str) -> String {
    format!(
        "<!doctype html><title>{title}</title>{STYLE}<header><b>Babyhuset</b><form action='/shop'>\
         <input name=q aria-label='Search products' placeholder='Search products'><button>Search</button></form></header>\
         {content}"
    )
}
