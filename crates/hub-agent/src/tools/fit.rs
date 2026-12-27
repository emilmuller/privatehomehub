//! What a model writes into a tool, held against what belongs there.
//!
//! Small models often know what they want and get only the form wrong: one name where a list belongs, a number in quotes,
//! an object as a text. As long as that can only mean one thing, it is understood. Everything else is answered with what
//! exactly is wrong and what belongs there, so that the next try works.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// Some put everything into one more object, which is called like this.
const WRAPS: [&str; 5] = ["input", "arguments", "parameters", "args", "properties"];
/// Nobody needs to read more names than this to find the right one.
const MOST_NAMES: usize = 30;

/// Brings it into the form that the schema asks for, where its meaning is clear.
pub fn fit(value: &mut Value, schema: &Value) {
    if let Value::Object(all) = &*value
        && let Some(known) = properties(schema)
        && let [(name, Value::Object(inside))] = &all.iter().collect::<Vec<_>>()[..]
        && WRAPS.contains(&name.as_str())
        && !known.contains_key(*name)
        && inside.keys().all(|name| known.contains_key(name))
    {
        *value = Value::Object(inside.clone());
    }
    fit_inside(value, schema);
}

fn fit_inside(value: &mut Value, schema: &Value) {
    if problem(value, schema, "").is_none() {
        return;
    }
    if let Some(one_of) = either(schema) {
        if one_of.iter().any(|kind| problem(value, kind, "").is_none()) {
            return;
        }
        let fitting = one_of.iter().find_map(|kind| {
            let mut fitted = value.clone();
            fit_inside(&mut fitted, kind);
            problem(&fitted, kind, "").is_none().then_some(fitted)
        });
        if let Some(fitted) = fitting {
            *value = fitted;
        }
        return;
    }
    if let Some(fitted) = converted(value, schema) {
        *value = fitted;
    }
    match value {
        Value::Object(all) => {
            for (name, one) in all.iter_mut() {
                let schema =
                    properties(schema).and_then(|known| known.get(name)).or(schema.get("additionalProperties"));
                if let Some(schema) = schema {
                    fit_inside(one, schema);
                }
            }
        }
        Value::Array(all) => {
            if let Some(schema) = schema.get("items") {
                all.iter_mut().for_each(|one| fit_inside(one, schema));
            }
        }
        _ => {}
    }
}

/// The same as another kind of value.
fn converted(value: &Value, schema: &Value) -> Option<Value> {
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        let given = value.as_str()?.trim();
        return options.iter().find(|one| one.as_str().is_some_and(|one| one.eq_ignore_ascii_case(given))).cloned();
    }
    let wants = |kind: &str| is_kind(schema, kind);
    match value {
        Value::String(text) => {
            let text = text.trim();
            // A list or an object that was written out once more.
            let inside = || serde_json::from_str::<Value>(text).ok();
            if wants("array") {
                return Some(inside().filter(Value::is_array).unwrap_or_else(|| vec![value.clone()].into()));
            }
            if wants("object") {
                return inside().filter(Value::is_object);
            }
            if wants("boolean") {
                return text.to_ascii_lowercase().parse().ok().map(Value::Bool);
            }
            let is_number = |one: &Value| one.is_number();
            (wants("integer") || wants("number"))
                .then(inside)
                .flatten()
                .filter(is_number)
                .map(|one| if wants("integer") { whole(&one).unwrap_or(one) } else { one })
        }
        Value::Null | Value::Array(_) => None,
        _ if wants("array") => Some(vec![value.clone()].into()),
        Value::Number(_) if wants("integer") => whole(value),
        Value::Number(_) | Value::Bool(_) if wants("string") => Some(value.to_string().into()),
        _ => None,
    }
}

/// 8.0 is 8, and only somebody who counts bytes sees a difference.
fn whole(value: &Value) -> Option<Value> {
    let number = value.as_f64().filter(|number| number.fract() == 0.0 && number.abs() < 9e15)?;
    Some((number as i64).into())
}

/// What is wrong with it, for the model that wrote it.
pub fn wrong(value: &Value, schema: &Value) -> Option<String> {
    problem(value, schema, "").or_else(|| not_known(value, schema, ""))
}

/// Names that nothing here knows. What stands there would be lost without a word, such as the last day of a search that
/// was called `to` and not `until`.
pub fn not_known(value: &Value, schema: &Value, at: &str) -> Option<String> {
    match value {
        Value::Object(all) => {
            let known = fields(schema)?;
            all.iter().find_map(|(name, one)| match known.get(name.as_str()) {
                Some(schema) => not_known(one, schema, &inside(at, name)),
                None if says_nothing(one) => None,
                None => {
                    let place = if at.is_empty() { String::new() } else { format!(" in {at}") };
                    Some(format!("There is no field “{name}”{place}. The fields are: {}", names(&known)))
                }
            })
        }
        Value::Array(all) => {
            let schema = schema.get("items")?;
            all.iter().enumerate().find_map(|(number, one)| not_known(one, schema, &format!("{at}[{number}]")))
        }
        _ => None,
    }
}

fn problem(value: &Value, schema: &Value, at: &str) -> Option<String> {
    let here = || if at.is_empty() { "The input".to_owned() } else { format!("“{at}”") };
    if let Some(one_of) = either(schema) {
        // The one that it comes closest to says best what is missing.
        let mut problems = Vec::new();
        for kind in one_of {
            problems.push(problem(value, kind, at)?);
        }
        return problems.into_iter().max_by_key(|problem| problem.contains(" is missing"));
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        let all = || options.iter().map(|one| one.as_str().map_or(one.to_string(), str::to_owned)).collect::<Vec<_>>();
        return (!options.contains(value)).then(|| format!("{} has to be one of these: {}", here(), all().join(", ")));
    }
    let kinds = kinds(schema);
    if !kinds.is_empty() && !kinds.iter().any(|kind| is_one(value, kind)) {
        let kinds: Vec<_> = kinds.iter().map(|kind| in_words(kind)).collect();
        return Some(format!("{} has to be {}{}", here(), kinds.join(" or "), about(schema)));
    }
    match value {
        Value::Object(all) => {
            let known = properties(schema);
            let needed =
                schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
            for name in needed {
                if all.get(name).is_none_or(Value::is_null) {
                    let about = known.and_then(|known| known.get(name)).map(about).unwrap_or_default();
                    return Some(format!("“{}” is missing{about}", inside(at, name)));
                }
            }
            all.iter().filter(|(_, one)| !one.is_null()).find_map(|(name, one)| {
                let schema = known.and_then(|known| known.get(name)).or(schema.get("additionalProperties"))?;
                problem(one, schema, &inside(at, name))
            })
        }
        Value::Array(all) => {
            let schema = schema.get("items")?;
            all.iter().enumerate().find_map(|(number, one)| problem(one, schema, &format!("{at}[{number}]")))
        }
        _ => None,
    }
}

fn inside(at: &str, name: &str) -> String {
    if at.is_empty() { name.to_owned() } else { format!("{at}.{name}") }
}

/// What the schema says about it, as the end of a sentence.
fn about(schema: &Value) -> String {
    let about = schema.get("description").and_then(Value::as_str).map(|about| format!(": {about}"));
    about.unwrap_or_default()
}

fn names(known: &BTreeMap<&str, &Value>) -> String {
    known.keys().take(MOST_NAMES).copied().collect::<Vec<_>>().join(", ")
}

fn says_nothing(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(all) => all.is_empty(),
        Value::Object(all) => all.is_empty(),
        _ => false,
    }
}

fn properties(schema: &Value) -> Option<&Map<String, Value>> {
    schema.get("properties")?.as_object()
}

/// Everything that can stand there, if nothing else can.
fn fields(schema: &Value) -> Option<BTreeMap<&str, &Value>> {
    let has = |name: &&str| schema.get(name).is_some_and(|value| *value != Value::Bool(false));
    if ["additionalProperties", "patternProperties", "allOf", "$ref"].iter().any(has) {
        return None;
    }
    let own = properties(schema).into_iter().flatten();
    let mut all: BTreeMap<_, _> = own.map(|(name, schema)| (name.as_str(), schema)).collect();
    for kind in either(schema).into_iter().flatten().filter(|kind| is_kind(kind, "object")) {
        all.extend(fields(kind)?);
    }
    (!all.is_empty()).then_some(all)
}

/// The kinds of values that it can be, if there are several with something of their own.
fn either(schema: &Value) -> Option<&Vec<Value>> {
    schema.get("anyOf").or(schema.get("oneOf"))?.as_array().filter(|all| !all.is_empty())
}

fn kinds(schema: &Value) -> Vec<&str> {
    match schema.get("type") {
        Some(Value::String(kind)) => vec![kind],
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

fn is_kind(schema: &Value, kind: &str) -> bool {
    kinds(schema).contains(&kind)
}

fn is_one(value: &Value, kind: &str) -> bool {
    match kind {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

fn in_words(kind: &str) -> &str {
    match kind {
        "null" => "null",
        "boolean" => "true or false",
        "integer" => "a whole number",
        "number" => "a number",
        "string" => "text",
        "array" => "a list",
        "object" => "an object",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Value {
        json!({ "type": "object", "required": ["database"], "properties": {
            "database": { "type": "string", "description": "home or private." },
            "ids": { "type": "array", "items": { "type": "string" } },
            "most": { "type": "integer" },
            "is_new": { "type": "boolean" },
            "as": { "type": "string", "enum": ["usual", "pictures"] },
            "events": { "type": "array", "items": { "type": "object", "required": ["title"], "properties": {
                "title": { "type": "string" },
                "who": { "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] },
            } } },
            "values": { "type": "object", "additionalProperties": true },
        } })
    }

    fn fitted(mut value: Value) -> Value {
        fit(&mut value, &schema());
        value
    }

    #[test]
    fn what_is_clear_is_understood() {
        for (written, meant) in [
            (json!({ "database": "home", "ids": "a" }), json!({ "database": "home", "ids": ["a"] })),
            (json!({ "database": "home", "ids": "[\"a\", \"b\"]" }), json!({ "database": "home", "ids": ["a", "b"] })),
            (json!({ "database": "home", "ids": [7] }), json!({ "database": "home", "ids": ["7"] })),
            (json!({ "database": "home", "most": "8" }), json!({ "database": "home", "most": 8 })),
            (json!({ "database": "home", "most": 8.0 }), json!({ "database": "home", "most": 8 })),
            (json!({ "database": "home", "is_new": "True" }), json!({ "database": "home", "is_new": true })),
            (json!({ "database": "home", "as": "Pictures" }), json!({ "database": "home", "as": "pictures" })),
            (json!({ "input": { "database": "home" } }), json!({ "database": "home" })),
            (
                json!({ "database": "home", "events": { "title": "Dentist", "who": 7 } }),
                json!({ "database": "home", "events": [{ "title": "Dentist", "who": "7" }] }),
            ),
            (
                json!({ "database": "home", "events": "[{\"title\": \"Dentist\"}]" }),
                json!({ "database": "home", "events": [{ "title": "Dentist" }] }),
            ),
        ] {
            assert_eq!(fitted(written.clone()), meant, "{written}");
            assert_eq!(wrong(&meant, &schema()), None, "{meant}");
        }
        // Whatever fits stays as it is, and nobody guesses at the rest.
        for same in [
            json!({ "database": "home", "values": { "ids": "a", "most": "8" }, "is_new": null }),
            json!({ "database": "home", "most": "a few" }),
            json!({ "database": "home", "as": "text" }),
            json!({ "events": [{}] }),
            json!("{ \"database\": "),
        ] {
            assert_eq!(fitted(same.clone()), same);
        }
    }

    #[test]
    fn it_says_what_is_wrong() {
        let said = |value: Value| wrong(&value, &schema()).unwrap_or_default();
        assert_eq!(said(json!({ "ids": ["a"] })), "“database” is missing: home or private.");
        assert_eq!(said(json!({ "database": null })), "“database” is missing: home or private.");
        assert_eq!(said(json!({ "database": "home", "most": "a few" })), "“most” has to be a whole number");
        assert_eq!(said(json!({ "database": "home", "as": "text" })), "“as” has to be one of these: usual, pictures");
        assert_eq!(said(json!({ "database": "home", "events": [{}] })), "“events[0].title” is missing");
        let lost = said(json!({ "database": "home", "events": [{ "title": "Dentist", "until": "2026-12-24" }] }));
        assert_eq!(lost, "There is no field “until” in events[0]. The fields are: title, who");
        assert_eq!(said(json!({ "database": "home", "until": "", "values": { "any": 1 } })), "");
        // What the hub does not know, it does not judge.
        assert_eq!(wrong(&json!({ "a": 1 }), &json!({ "$ref": "#/$defs/A" })), None);
        assert_eq!(wrong(&json!({ "a": 1 }), &json!(true)), None);
    }
}
