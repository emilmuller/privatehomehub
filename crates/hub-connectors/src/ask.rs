//! Questions that a server asks while it does something, and what people answer.

use std::collections::BTreeMap;

use hub_protocol::connectors::{Field, FieldChoice, FieldKind, FormAnswers, Page, Question};
use rmcp::model::{ElicitRequestParams, ElicitResult, ElicitationAction, InputRequest, InputResponses};
use serde_json::{Map, Value};
use url::Url;

/// What somebody did with a form.
#[derive(Debug, Clone)]
pub enum Said {
    Answered(FormAnswers),
    /// They don't want to say it. The server may go on without it.
    Declined,
}

const LONGEST: usize = 2_000;

fn short(text: &str) -> String {
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The question of a server for people, or why nobody should answer it.
pub fn question(key: &str, asked: &ElicitRequestParams) -> Result<Question, String> {
    let key = key.to_owned();
    match asked {
        ElicitRequestParams::FormElicitationParams { message, requested_schema, .. } => {
            let schema = serde_json::to_value(requested_schema).unwrap_or_default();
            let order = requested_schema.property_order.clone();
            Ok(Question { key, message: short(message), page: None, fields: fields(&schema, order) })
        }
        ElicitRequestParams::UrlElicitationParams { message, url, .. } => {
            let address = Url::parse(url).ok().filter(|url| {
                let is_here = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
                url.scheme() == "https" || (url.scheme() == "http" && is_here)
            });
            let address = address.ok_or("The server wants to open a page without a safe address")?;
            let site = hub_internet::owner_of(address.as_str()).unwrap_or_default();
            let page = Some(Page { address: address.into(), site });
            Ok(Question { key, message: short(message), page, fields: Vec::new() })
        }
        _ => Err("The server asks for something that the hub doesn't know".into()),
    }
}

/// The same for what the newest version sends instead of a result.
pub fn questions(asked: &BTreeMap<String, InputRequest>) -> Result<Vec<Question>, String> {
    let one = |(key, asked): (&String, &InputRequest)| match asked {
        InputRequest::Elicitation(asked) => question(key, &asked.params),
        // The hub says to every server that it can't do these.
        _ => Err("The server asks for something that the hub doesn't offer".into()),
    };
    asked.iter().map(one).collect()
}

fn fields(schema: &Value, order: Option<Vec<String>>) -> Vec<Field> {
    let Some(properties) = schema["properties"].as_object() else { return Vec::new() };
    let needed: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let names = order.unwrap_or_else(|| properties.keys().cloned().collect());
    let field = |name: String| {
        let about = properties.get(&name)?;
        let text = |key: &str| about[key].as_str().filter(|text| !text.is_empty()).map(short);
        Some(Field {
            label: text("title").unwrap_or_else(|| name.clone()),
            about: text("description"),
            kind: kind(about),
            is_needed: needed.contains(&name.as_str()),
            default: about.get("default").filter(|default| !default.is_null()).cloned(),
            name,
        })
    };
    names.into_iter().filter_map(field).collect()
}

fn kind(about: &Value) -> FieldKind {
    let is_many = about["type"] == "array";
    let choices = choices(if is_many { &about["items"] } else { about });
    if !choices.is_empty() {
        return FieldKind::Choice { choices, is_many };
    }
    match about["type"].as_str() {
        Some("boolean") => FieldKind::YesNo,
        Some(number @ ("integer" | "number")) => FieldKind::Number {
            least: about["minimum"].as_f64(),
            most: about["maximum"].as_f64(),
            is_whole: number == "integer",
        },
        _ => {
            let example = match about["format"].as_str() {
                Some("email") => Some("name@example.com"),
                Some("uri") => Some("https://example.com"),
                Some("date") => Some("2026-12-31"),
                Some("date-time") => Some("2026-12-31T18:00:00Z"),
                _ => None,
            };
            let most = about["maxLength"].as_u64().and_then(|most| u32::try_from(most).ok());
            FieldKind::Text { most, example: example.map(str::to_owned) }
        }
    }
}

/// There are three ways to write them.
fn choices(about: &Value) -> Vec<FieldChoice> {
    if let Some(titled) = about["oneOf"].as_array().or_else(|| about["anyOf"].as_array()) {
        let one = |choice: &Value| {
            let value = choice["const"].as_str()?.to_owned();
            Some(FieldChoice { label: choice["title"].as_str().unwrap_or(&value).to_owned(), value })
        };
        return titled.iter().filter_map(one).collect();
    }
    let names = about["enumNames"].as_array();
    let one = |(at, value): (usize, &Value)| {
        let value = value.as_str()?.to_owned();
        let label = names.and_then(|names| names.get(at)?.as_str()).unwrap_or(&value).to_owned();
        Some(FieldChoice { value, label })
    };
    about["enum"].as_array().into_iter().flatten().enumerate().filter_map(one).collect()
}

/// The answer to one question, the way a server gets it.
pub fn answer(question: &Question, said: &Said) -> ElicitResult {
    let Said::Answered(answers) = said else { return ElicitResult::new(ElicitationAction::Decline) };
    let accepted = ElicitResult::new(ElicitationAction::Accept);
    if question.page.is_some() {
        return accepted;
    }
    let answers = answers.get(&question.key);
    let given = |field: &Field| {
        let value = answers.and_then(|answers| answers.get(&field.name)).or(field.default.as_ref())?;
        Some((field.name.clone(), value.clone()))
    };
    accepted.with_content(Value::Object(question.fields.iter().filter_map(given).collect::<Map<_, _>>()))
}

pub fn answers(questions: &[Question], said: &Said) -> InputResponses {
    let one =
        |question: &Question| (question.key.clone(), serde_json::to_value(answer(question, said)).unwrap_or_default());
    questions.iter().map(one).collect()
}
