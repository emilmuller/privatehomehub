//! Reads one automation as it is in the files of Home Assistant, with the blueprint that it was made from.

use serde_json::{Map, Value};

pub type Table = Map<String, Value>;

/// What stands in the place of `!input name` until it's filled in. Nobody types this.
const INPUT: &str = "\u{1}input ";

/// The automation, with what was entered into its blueprint put in place.
pub fn automation(code: &str) -> Option<Table> {
    // The hub puts the blueprint behind it.
    let (item, blueprint) = match code.split_once("\n# The blueprint ") {
        Some((item, blueprint)) => (item, Some(blueprint.split_once('\n')?.1)),
        None => (code, None),
    };
    let mut item = match parse(item)? {
        Value::Array(all) => all.into_iter().next()?,
        other => other,
    };
    let item = item.as_object_mut()?;
    let Some(uses) = item.remove("use_blueprint") else { return Some(std::mem::take(item)) };
    let mut whole = match parse(blueprint?)? {
        Value::Object(whole) => whole,
        _ => return None,
    };
    let about = whole.remove("blueprint")?;
    let mut inputs = Table::new();
    defaults(about.get("input"), &mut inputs);
    if let Some(Value::Object(entered)) = uses.get("input") {
        inputs.extend(entered.clone());
    }
    for (name, value) in std::mem::take(item) {
        whole.insert(name, value);
    }
    fill(Value::Object(whole), &inputs)?.as_object().cloned()
}

fn parse(text: &str) -> Option<Value> {
    // A reader of YAML forgets what a name with an exclamation mark said.
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("!input ") {
        let after = after.trim_start_matches(' ');
        let end = after.find(|letter: char| !letter.is_alphanumeric() && letter != '_' && letter != '-');
        let (name, left) = after.split_at(end.unwrap_or(after.len()));
        plain.push_str(before);
        plain.push_str(&format!("\"\\x01input {name}\""));
        rest = left;
    }
    plain.push_str(rest);
    serde_saphyr::from_str(&plain).ok()
}

/// What counts when nobody has entered anything. Inputs can be in sections.
fn defaults(inputs: Option<&Value>, all: &mut Table) {
    for (name, about) in inputs.and_then(Value::as_object).into_iter().flatten() {
        if let Some(default) = about.get("default") {
            all.insert(name.clone(), default.clone());
        }
        defaults(about.get("input"), all);
    }
}

fn fill(value: Value, inputs: &Table) -> Option<Value> {
    Some(match value {
        Value::String(text) => match text.strip_prefix(INPUT) {
            Some(name) => inputs.get(name)?.clone(),
            None => Value::String(text),
        },
        Value::Array(all) => {
            let mut filled = Vec::new();
            for one in all {
                let is_input = matches!(&one, Value::String(text) if text.starts_with(INPUT));
                match fill(one, inputs)? {
                    // Several actions, in the place of one.
                    Value::Array(several) if is_input => filled.extend(several),
                    one => filled.push(one),
                }
            }
            Value::Array(filled)
        }
        Value::Object(all) => {
            let filled = all.into_iter().map(|(name, value)| Some((name, fill(value, inputs)?)));
            Value::Object(filled.collect::<Option<_>>()?)
        }
        other => other,
    })
}

/// One thing or a list of them, as Home Assistant takes both nearly everywhere.
pub fn list(value: Option<&Value>) -> Vec<&Value> {
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(all)) => all.iter().collect(),
        Some(one) => vec![one],
    }
}

/// A list of names, which can also be in one text with commas.
pub fn names(value: Option<&Value>) -> Option<Vec<String>> {
    let mut all = Vec::new();
    for one in list(value) {
        all.extend(one.as_str()?.split(',').map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()));
    }
    Some(all)
}

/// `on` without quotes is yes in the YAML of Home Assistant.
pub fn words(value: Option<&Value>) -> Option<Vec<String>> {
    let word = |one: &Value| match one {
        Value::String(word) => Some(word.clone()),
        Value::Bool(is_on) => Some(if *is_on { "on" } else { "off" }.into()),
        _ => None,
    };
    list(value).into_iter().map(word).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_blueprint_gets_what_was_entered() {
        let code = "- id: '1'\n  alias: Hall\n  use_blueprint:\n    path: a/b.yaml\n    input:\n      lamp:\n        \
                    entity_id: light.hall\n      more:\n      - action: light.turn_off\n\n# The blueprint a/b.yaml:\n\
                    blueprint:\n  name: B\n  input:\n    lamp:\n      name: Lamp\n    section:\n      input:\n        \
                    wait:\n          default: 120\n    more:\n      default: []\nmode: restart\nactions:\n- action: \
                    light.turn_on\n  target: !input lamp\n- delay: !input wait\n- !input more";
        let read = automation(code).unwrap();
        assert_eq!(read["alias"], "Hall");
        assert_eq!(
            read["actions"],
            json!([
                { "action": "light.turn_on", "target": { "entity_id": "light.hall" } },
                { "delay": 120 },
                { "action": "light.turn_off" },
            ])
        );
        assert_eq!(
            automation(&code.replace("name: Lamp", "x: y").replace("      lamp:\n        entity_id: light.hall\n", "")),
            None,
            "nobody has entered a lamp"
        );
        assert_eq!(automation(code.split("\n\n").next().unwrap()), None, "the blueprint isn't there");
    }

    #[test]
    fn one_and_several_read_the_same() {
        let code = "id: a\ntrigger:\n  platform: state\n  entity_id: light.a, light.b\n  to: on";
        let read = automation(code).unwrap();
        let trigger = list(read.get("trigger"))[0];
        assert_eq!(names(trigger.get("entity_id")).unwrap(), ["light.a", "light.b"]);
        assert_eq!(words(trigger.get("to")).unwrap(), ["on"]);
    }
}
