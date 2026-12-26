//! Friends who run their own version of the hub. It can do things that nobody else's hub has heard of, so this shows what
//! people see of them. The rules for that are in `docs/between-homes.md`.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::header::CONTENT_LENGTH,
    middleware::{self, Next},
    response::Response,
};
use hub_client::{
    Chats,
    messenger::Content,
    protocol::homes::{Feature, Software},
};
use hub_homes::About;
use serde_json::{Value, json};
use uuid::Uuid;

const SOURCE: &str = "https://github.com/hansen-example/privatehomehub/tree/recipes";

/// What such a fork would change in its own code.
pub fn between_homes(routes: Router, mut about: About) -> (Router, About) {
    about.software = Some(Software { name: "Hansen Hub".into(), version: "0.9.0".into(), source: Some(SOURCE.into()) });
    about.features.extend([
        Feature {
            name: "io.github.hansen-example.recipes".into(),
            title: Some("Recipes".into()),
            about: Some("Shares recipes with their ingredients and steps, and puts what is missing on a list".into()),
            source: Some(SOURCE.into()),
        },
        Feature {
            name: "io.github.hansen-example.polls".into(),
            title: Some("Polls".into()),
            about: Some("Lets people vote in chats and posts".into()),
            source: None,
        },
    ]);
    // Something that only our hub has, to see that side as well.
    about.features.retain(|feature| feature.name != "guests");
    (hub_conformance::newer(routes.layer(middleware::from_fn(with_more))), about)
}

async fn with_more(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let add: fn(&mut Value) = match path.as_str() {
        "/v1/shared" => |list| {
            let recipe = json!({
                "area": "io.github.hansen-example.recipes", "item": "1", "name": "Grandma's waffles", "icon": "🧇",
                "since": "2026-12-20T17:00:00Z",
            });
            list["items"].as_array_mut().into_iter().for_each(|items| items.push(recipe.clone()));
        },
        "/v1/posts" => |list| {
            let poll = json!({
                "name": "io.github.hansen-example.polls",
                "text": "Poll: sledding on Saturday or on Sunday? Saturday has 3 votes",
                "data": { "options": ["Saturday", "Sunday"], "votes": [3, 0] },
            });
            let posts = list["items"].as_array_mut().into_iter().flatten().filter(|item| item.get("text").is_some());
            posts.take(1).for_each(|post| post["extras"] = json!([poll]));
        },
        path if path.starts_with("/v1/screens/") => |look| {
            let map = json!({ "part": "snow_map", "of": "the way to the cabin" });
            look["parts"].as_array_mut().into_iter().for_each(|parts| parts.push(map.clone()));
        },
        _ => return next.run(request).await,
    };
    let (mut parts, body) = next.run(request).await.into_parts();
    let Ok(all) = to_bytes(body, usize::MAX).await else { return Response::from_parts(parts, Body::empty()) };
    let Ok(mut value) = serde_json::from_slice(&all) else { return Response::from_parts(parts, all.into()) };
    add(&mut value);
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, value.to_string().into())
}

/// What only their app can write.
pub fn write(kari: &Chats, chat: Uuid) -> anyhow::Result<()> {
    let poll = json!({
        "name": "io.github.hansen-example.polls",
        "text": "Poll: raclette or tacos?",
        "data": { "options": ["Raclette", "Tacos"] },
    });
    let dice = "io.github.hansen-example.dice";
    for content in [
        json!({ "type": "text", "text": "What do we eat on New Year's Eve?", "extras": [poll] }),
        json!({ "type": dice, "text": "Rolled a 6, so Kari chooses the music", "rolled": 6 }),
        json!({ "type": dice, "rolled": 3 }),
    ] {
        kari.say(chat, Content::Unknown(content))?;
    }
    Ok(())
}
