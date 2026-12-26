//! A clinic that only pretends, where people sign in by approving it in an app on their phone, or with a passkey. So everything that the
//! assistant does behind such a sign-in can be looked at without anybody's real account.
//!
//! It is two websites, as in real life: the clinic, and the service where people prove who they are.

use std::{net::SocketAddr, sync::OnceLock};

use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use jiff::{ToSpan, ZonedDateTime, civil::Date};
use serde_json::json;

use crate::pretend_ai::{Say, pause};

static PORT: OnceLock<u16> = OnceLock::new();

/// Whoever has signed in is signed out again after so many seconds, so that the next time can be looked at as well.
const SIGNED_IN_FOR: u32 = 300;
/// How long somebody needs to find their phone, in milliseconds.
const PHONE: u32 = 6000;

pub fn router(address: SocketAddr) -> Router {
    PORT.get_or_init(|| address.port());
    Router::new().route("/", get(start)).route("/letter", get(letter)).route("/in", get(comes_in))
}

fn at(site: &str) -> String {
    format!("http://{site}.localhost:{}/", PORT.get().copied().unwrap_or_default())
}

fn is_in(headers: &HeaderMap) -> bool {
    let cookies = headers.get(header::COOKIE).and_then(|cookies| cookies.to_str().ok()).unwrap_or_default();
    cookies.contains("patient=bob")
}

/// In three weeks, at 9:30.
fn appointment() -> Date {
    ZonedDateTime::now().date().saturating_add(21.days())
}

async fn start(headers: HeaderMap) -> Response {
    pause(300).await;
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    match host.split('.').next().unwrap_or_default() {
        "id" => Html(identity()).into_response(),
        "clinic" if is_in(&headers) => Html(clinic(
            "Your health",
            "<h1>Hello, Bob</h1><div class=grid>\
             <a class=tile href=/letter><b>New letter</b><span>From the Department of Orthopedics, today</span></a>\
             <a class=tile href=/#tests><b>Test results</b><span>Nothing new</span></a>\
             <a class=tile href=/#medicines><b>Medicines</b><span>2 prescriptions</span></a>\
             <a class=tile href=/#appointments><b>Appointments</b><span>1 to come</span></a></div>",
        ))
        .into_response(),
        "clinic" => Html(clinic(
            "Welcome",
            &format!(
                "<h1>Your health, in one place</h1><p>Read letters and test results, and book appointments.</p>\
                 <a class=button href='{}'>Log in</a>",
                at("id")
            ),
        ))
        .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn letter(headers: HeaderMap) -> Response {
    pause(300).await;
    if !is_in(&headers) {
        return Redirect::to("/").into_response();
    }
    let letter = format!(
        "<article><h1>Your appointment for the knee</h1><p>Dear Bob,</p><p>You have an appointment on {} at 09:30 with \
         Dr. Nora Lind, second floor, room 214.</p><p>Please don't take painkillers on the same day, and bring the \
         pictures from last time.</p><button type=button>Change appointment</button></article>",
        appointment().strftime("%A, %-d %B %Y")
    );
    Html(clinic("Your appointment", &letter)).into_response()
}

async fn comes_in() -> impl IntoResponse {
    let cookie = format!("patient=bob; Path=/; HttpOnly; Max-Age={SIGNED_IN_FOR}");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/"))
}

const STYLE: &str = "<style>
    * { box-sizing: border-box } body { margin: 0; font: 17px/1.5 system-ui, sans-serif; color: #17313a; background: #eef4f3 }
    header { padding: 18px 40px; font-weight: 700; font-size: 20px; color: #0b6b62; background: #fff; box-shadow: 0 1px #0001 }
    main { max-width: 760px; margin: 0 auto; padding: 48px 32px } h1 { margin: 0 0 16px; font-size: 30px; line-height: 1.2 }
    .button, button { display: inline-block; margin-top: 16px; padding: 12px 26px; font: inherit; font-weight: 600; color: #fff;
        background: #0b6b62; border: 0; border-radius: 12px; text-decoration: none }
    .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 16px }
    .tile, article, .box { display: grid; gap: 4px; padding: 22px; color: inherit; text-decoration: none; background: #fff;
        border-radius: 16px; box-shadow: 0 2px 14px #0b6b6214 } .tile span { color: #55707a }
    article { gap: 8px; justify-items: start } p { margin: 0 }
</style>";

fn clinic(title: &str, content: &str) -> String {
    format!(
        "<!doctype html><title>{title} – Fjord Clinic</title>{STYLE}<header>Fjord Clinic</header><main>{content}</main>"
    )
}

fn identity() -> String {
    format!(
        r#"<!doctype html><title>Pretend ID</title>{STYLE}<style>
            body {{ background: #ece9f6 }} header, button {{ --c: #4b3aa8 }} header {{ color: var(--c) }}
            button {{ background: var(--c) }} .other {{ margin: 0; color: var(--c); background: none }} .box {{ max-width: 420px; margin: 0 auto; gap: 14px; padding: 32px }}
            input {{ width: 100%; margin-top: 6px; padding: 12px 16px; font: inherit; border: 1px solid #bbb; border-radius: 12px }}
            .ring {{ width: 56px; height: 56px; margin: 8px auto; border: 5px solid #4b3aa830; border-top-color: #4b3aa8;
                border-radius: 50%; animation: turn 1s linear infinite }} @keyframes turn {{ to {{ rotate: 1turn }} }}
            </style><header>Pretend ID</header><main><div class=box id=box>
            <h1>Who are you?</h1><label>National identity number<input id=who inputmode=numeric autofocus></label>
            <button id=next>Next</button><button id=key class=other>Use a passkey</button></div></main><script>
            const there = '{there}in';
            next.onclick = () => {{
                if (!who.value) return;
                box.innerHTML = '<h1>Approve in your app</h1><p>Open Pretend ID on your phone and approve.</p><div class=ring></div>';
                setTimeout(() => location.href = there, {PHONE});
            }};
            key.onclick = async () => {{
                try {{
                    await navigator.credentials.get({{ publicKey: {{ challenge: crypto.getRandomValues(new Uint8Array(32)) }} }});
                    location.href = there;
                }} catch {{ key.textContent = 'There is no passkey here'; }}
            }};
            who.onkeydown = event => {{ if (event.key === 'Enter') next.click(); }};</script>"#,
        there = at("clinic")
    )
}

/// What the pretend AI does there. `last` is what the last step brought.
pub fn visit(last: Option<&str>) -> Say {
    let Some(last) = last else {
        let why = "Read the new letter and put the appointment in your calendar";
        return Say { calls: vec![("visit_site", json!({ "site": at("clinic"), "why": why }))], ..Say::default() };
    };
    let day = appointment();
    // Every link has a number, such as [7: New letter].
    let letter = last.split_once(": New letter").and_then(|(before, _)| before.rsplit_once('[')?.1.parse::<u32>().ok());
    if let Some(link) = letter {
        let steps = json!({ "purpose": "Reading the new letter", "steps": [{ "click": link }] });
        return Say { calls: vec![("browser_use", steps)], ..Say::default() };
    }
    let is_noted = last.contains("Knee appointment");
    if !is_noted && last.contains("Dr. Nora Lind") {
        let event = json!({
            "calendar": "Personal", "title": "Knee appointment", "start": format!("{day}T09:30"),
            "end": format!("{day}T10:00"), "location": "Fjord Clinic, second floor, room 214",
            "notes": "With Dr. Nora Lind. No painkillers on the same day, and bring the pictures from last time."
        });
        return Say {
            thinking: "The letter has a day and a time, so it belongs in the calendar.",
            calls: vec![("save_event", event)],
            ..Say::default()
        };
    }
    let made = match is_noted {
        true => format!(
            "You have an appointment for your knee on {} at 09:30 with Dr. Nora Lind. I added it to your calendar, with \
             what you need to bring.",
            day.strftime("%A, %-d %B")
        ),
        false => "I haven't read the letter. It's still there when you sign in.".into(),
    };
    Say { made, ..Say::default() }
}
