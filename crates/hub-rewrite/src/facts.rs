//! What is known for certain at the moment when an automation starts, and what its templates make of that. Many ask which
//! button it was, and the answer is already known for each of them.

use std::{fmt, sync::Arc};

use minijinja::{
    Environment, Error, ErrorKind, UndefinedBehavior, Value as Found,
    value::{Enumerator, Object, Serde, ValueKind},
};
use serde_json::{Map, Value};

/// More work than this is no simple template.
const FUEL: u64 = 20_000;

#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// By their names in templates. What is in `trigger` is only what is known about it.
    known: Map<String, Value>,
}

impl Facts {
    pub fn new(trigger: Value) -> Self {
        Self { known: Map::from_iter([("trigger".to_owned(), trigger)]) }
    }

    pub fn trigger(&self, name: &str) -> Option<&Value> {
        self.known["trigger"].get(name)
    }

    /// Remembers what an automation calls something. What can't be said before it runs is unknown to whoever asks for it.
    pub fn learn(&mut self, name: &str, value: &Value) {
        let value = self.value(value).unwrap_or_else(unknown);
        self.known.insert(name.into(), value);
    }

    /// The value with all templates in it worked out. Nothing if that needs more than what is known.
    pub fn value(&self, value: &Value) -> Option<Value> {
        Some(match value {
            Value::String(text) if text.contains("{{") || text.contains("{%") => self.worked_out(text)?,
            Value::Array(all) => Value::Array(all.iter().map(|one| self.value(one)).collect::<Option<_>>()?),
            Value::Object(all) => {
                let all = all.iter().map(|(name, one)| Some((name.clone(), self.value(one)?)));
                Value::Object(all.collect::<Option<_>>()?)
            }
            other => other.clone(),
        })
    }

    pub fn text(&self, value: &Value) -> Option<String> {
        match self.value(value)? {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    /// Whether a condition in a template is met.
    pub fn is_true(&self, template: &str) -> Option<bool> {
        Some(match self.worked_out(template)? {
            Value::Bool(is_true) => is_true,
            Value::String(text) => text.eq_ignore_ascii_case("true"),
            _ => false,
        })
    }

    fn worked_out(&self, text: &str) -> Option<Value> {
        let mut environment = Environment::new();
        environment.set_undefined_behavior(UndefinedBehavior::Strict);
        environment.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
        environment.set_fuel(Some(FUEL));
        let trigger = self.known.get("trigger").cloned().unwrap_or_default();
        let about = move |of: &str, name: &str| {
            let to = &trigger["to_state"];
            let value = to["attributes"].get(name).filter(|_| to["entity_id"] == of);
            value.cloned().ok_or_else(not_known)
        };
        let has = about.clone();
        environment.add_function("state_attr", move |of: String, name: String| about(&of, &name).map(known));
        environment.add_function("is_state_attr", move |of: String, name: String, is: Found| {
            Ok::<_, Error>(known(has(&of, &name)?) == is)
        });
        let facts = Found::from_pairs(self.known.iter().map(|(name, value)| (name.clone(), known(value.clone()))));
        let text = text.trim();
        let whole = text.strip_prefix("{{").and_then(|text| text.strip_suffix("}}"));
        let found = match whole.filter(|inside| !inside.contains("{{") && !inside.contains("}}")) {
            Some(expression) => {
                environment.compile_expression(expression.trim_matches('-').trim()).ok()?.eval(facts).ok()?
            }
            None => Found::from(environment.render_str(text, facts).ok()?.trim()),
        };
        match found.kind() {
            ValueKind::Undefined | ValueKind::Invalid => None,
            ValueKind::String => Some(as_python(found.as_str()?)),
            _ => serde_json::to_value(&found).ok(),
        }
    }
}

/// Home Assistant makes a number of a text that looks like one.
fn as_python(text: &str) -> Value {
    match text {
        "True" => true.into(),
        "False" => false.into(),
        _ => match text.parse::<i64>() {
            Ok(number) => number.into(),
            Err(_) => {
                text.parse::<f64>().ok().filter(|number| number.is_finite()).map_or_else(|| text.into(), Value::from)
            }
        },
    }
}

fn not_known() -> Error {
    Error::new(ErrorKind::UndefinedError, "Nobody knows that before it runs")
}

/// What stands for a value that nobody knows yet, among those that are known.
fn unknown() -> Value {
    Value::String("\u{1}unknown".into())
}

/// A table that says so when somebody asks for something that isn't in it, instead of taking it for empty.
#[derive(Debug)]
struct Table(Map<String, Value>);

impl Object for Table {
    fn get_value(self: &Arc<Self>, key: &Found) -> Option<Found> {
        Some(self.0.get(key.as_str()?).map_or_else(|| Found::from(not_known()), |value| known(value.clone())))
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::NonEnumerable
    }

    fn render(self: &Arc<Self>, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        Err(fmt::Error)
    }
}

fn known(value: Value) -> Found {
    match value {
        Value::Object(all) => Found::from_object(Table(all)),
        value if value == unknown() => Found::from(not_known()),
        value => Found::from(Serde(value)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_template_is_worked_out_or_unknown() {
        let mut facts = Facts::new(json!({
            "id": "one",
            "to_state": { "entity_id": "event.a", "state": "2027", "attributes": { "event_type": "multi_press_1" } },
        }));
        facts.learn("kind", &json!("{{ trigger.to_state.attributes.event_type }}"));
        facts.learn("before", &json!("{{ trigger.from_state.state }}"));
        facts.learn("steps", &json!([1, 2]));
        let is = |template: &str| facts.is_true(template);
        assert_eq!(is("{{ kind == 'multi_press_1' and trigger.id in ['one', 'two'] }}"), Some(true));
        assert_eq!(is("{{ kind.startswith('long') }}"), Some(false));
        assert_eq!(is("{{ state_attr('event.a', 'event_type') != kind or steps | length > 2 }}"), Some(false));
        assert_eq!(is("{% if trigger.id == 'one' %}true{% else %}false{% endif %}"), Some(true));
        assert_eq!(is("{{ before != 'unavailable' }}"), None, "nobody knows what it was before");
        assert_eq!(is("{{ trigger.to_state.attributes.press_count == 2 }}"), None);
        assert_eq!(is("{{ trigger.to_state.attributes.press_count | default(1) == 2 }}"), None);
        assert_eq!(is("{{ state_attr('event.b', 'event_type') == kind }}"), None);
        assert_eq!(is("{{ is_state('light.a', 'on') }}"), None);
        assert_eq!(is("{{ now().hour > 7 }}"), None);
        assert_eq!(facts.value(&json!({ "a": ["{{ 20 + 1 }}", "b"] })), Some(json!({ "a": [21, "b"] })));
    }
}
