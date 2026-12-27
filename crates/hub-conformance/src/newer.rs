//! What homes say to each other, with things in it that nobody knows yet.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{
        HeaderMap,
        header::{CONTENT_LENGTH, CONTENT_TYPE},
    },
    middleware::{self, Next},
    response::Response,
};
use serde_json::{Map, Value, json};

/// The name of everything that is added. Nobody can own it, see RFC 2606.
pub(crate) const NEW: &str = "org.example.newer";

/// What this is about is a wish, and an entry that nobody knows could make another wish of it.
const ONLY_FIELDS: bool = false;
const ENTRIES_TOO: bool = true;

/// Puts this in front of what a hub answers to other homes. The hub hears newer homes, and they hear a newer hub.
pub fn newer(router: Router) -> Router {
    router.layer(middleware::from_fn(say_more))
}

async fn say_more(request: Request, next: Next) -> Response {
    // What a home says about itself, and not what it wants.
    let is_told = ["/meet", "/card", "/changed"].iter().any(|end| request.uri().path().ends_with(end));
    let (mut parts, body) = request.into_parts();
    let body = add_to(&mut parts.headers, body, if is_told { ENTRIES_TOO } else { ONLY_FIELDS }).await;
    let (mut parts, body) = next.run(Request::from_parts(parts, body)).await.into_parts();
    let body = add_to(&mut parts.headers, body, ENTRIES_TOO).await;
    Response::from_parts(parts, body)
}

async fn add_to(headers: &mut HeaderMap, body: Body, entries_too: bool) -> Body {
    let is_json = headers.get(CONTENT_TYPE).is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    if !is_json {
        return body;
    }
    let Ok(all) = to_bytes(body, usize::MAX).await else { return Body::empty() };
    let Ok(mut value) = serde_json::from_slice(&all) else { return all.into() };
    add(&mut value, entries_too);
    headers.remove(CONTENT_LENGTH);
    value.to_string().into()
}

/// Adds a field to every object, and an entry to every list of objects. Only what is one of several kinds stays as it is,
/// such as `{ "signal": { … } }`: whatever is new goes inside.
pub(crate) fn add(value: &mut Value, entries_too: bool) {
    match value {
        Value::Object(fields) => {
            fields.values_mut().for_each(|value| add(value, entries_too));
            if fields.len() == 1 && !fields.values().all(Value::is_array) {
                return;
            }
            fields.insert(NEW.into(), json!({ "since": 2 }));
        }
        Value::Array(entries) => {
            entries.iter_mut().for_each(|value| add(value, entries_too));
            if entries_too && entries.iter().all(Value::is_object) {
                entries.insert(0, Value::Object(Map::from_iter([(NEW.into(), "an entry".into())])));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_gets_something_new() {
        let mut card =
            json!({ "name": "a", "features": [{ "name": "photos", "a": 1 }], "topics": ["people"], "none": [] });
        add(&mut card, true);
        let new = json!({ "since": 2 });
        let features = json!([{ NEW: "an entry" }, { "name": "photos", "a": 1, NEW: new }]);
        let all =
            json!({ "name": "a", "features": features, "topics": ["people"], "none": [{ NEW: "an entry" }], NEW: new });
        assert_eq!(card, all);
        let mut wish = json!({ "ids": [], "to": [{ "a": 1, "b": 2 }], "what": { "signal": { "a": 1, "b": 2 } } });
        add(&mut wish, false);
        let inside = json!({ "a": 1, "b": 2, NEW: new });
        assert_eq!(wish, json!({ "ids": [], "to": [inside], "what": { "signal": inside }, NEW: new }));
    }
}
