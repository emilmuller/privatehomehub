//! What an element was handed, and what it has of its own.
//!
//! Somebody else may have made an element, so everything that it draws is one of two things. What the program around it
//! handed over does what it did there. Everything else is the element's own: its actions run where the element is kept
//! and never where the program is, and what it remembers has names of its own, so that two of them side by side do not
//! open and close together.
//!
//! To tell them apart, the hub signs what is handed over with who wrote it. An element cannot sign anything itself,
//! because a signature only counts on something that was handed over just like that.

use std::collections::HashSet;

use hub_protocol::{
    Audience,
    screens::{OfElement, Shares},
};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Where the signature stands.
const BY: &str = "__by";

/// How something that a press does begins, as JSON.
const ACTS: &[&str] = &["run", "set", "form", "ask", "screen", "share", "link"];

/// The ready-made parts that keep what somebody chose, under their name.
const KEEPS: &[&str] = &["tabs", "slider", "search"];

/// Who wrote something: the program itself, or an element in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Writer {
    /// Which element, see [`OfElement::copy`]. Nothing for the program itself.
    pub copy: String,
    /// Who may know what it writes.
    pub knows: Audience,
}

impl Writer {
    /// Who wrote an element that stands somewhere. `program` is who writes what nobody has signed.
    pub fn of(element: &Value, program: &Self) -> Self {
        Self::deserialize(&element[BY]).unwrap_or_else(|_| program.clone())
    }

    /// What the screen remembers for it under this name.
    pub fn called(&self, name: &str) -> String {
        if self.copy.is_empty() { name.into() } else { format!("{}/{name}", self.copy) }
    }

    /// Signs everything in there that nobody has signed yet and that does something, or will.
    pub fn sign(&self, value: &mut Value) {
        self.put(value, &json!(self));
    }

    fn put(&self, value: &mut Value, signature: &Value) {
        match value {
            Value::Array(all) => all.iter_mut().for_each(|one| self.put(one, signature)),
            Value::Object(all) if !all.contains_key(BY) => {
                let does = act_in(all).is_some() || all.contains_key("part") || is_element(all);
                all.values_mut().for_each(|one| self.put(one, signature));
                if does {
                    all.insert(BY.into(), signature.clone());
                }
            }
            _ => {}
        }
    }
}

/// Takes all signatures out again.
pub fn unsign(value: &mut Value) {
    match value {
        Value::Array(all) => all.iter_mut().for_each(unsign),
        Value::Object(all) => {
            all.remove(BY);
            all.values_mut().for_each(unsign);
        }
        _ => {}
    }
}

fn act_in(all: &Map<String, Value>) -> Option<&'static str> {
    let is_alone = all.keys().filter(|key| *key != BY).count() == 1;
    ACTS.iter().copied().find(|act| is_alone && all.contains_key(*act))
}

fn is_element(all: &Map<String, Value>) -> bool {
    all.get("tag").and_then(Value::as_str).is_some_and(|tag| tag.contains('-') && !hub_design::is_shape(tag))
}

/// The element that has drawn something.
pub struct Drawer<'a> {
    pub is: OfElement,
    pub version: Uuid,
    /// What people call it.
    pub name: &'a str,
    /// Its own actions.
    pub actions: &'a [String],
    /// Who has it, and so gets to see what it saves.
    pub audience: Audience,
    /// Who may know what it writes. If those are fewer, it was handed something that the others do not know.
    pub knows: Audience,
    /// Whether an id is one that everybody at home has anyway.
    pub is_known: &'a dyn Fn(&Uuid) -> bool,
    /// Whether something that it has drawn asks before it shares anything.
    pub asks: bool,
}

impl Drawer<'_> {
    /// Goes through what the element has drawn after somebody has given it this. The error says what it may not do.
    pub fn own(&mut self, drawn: &mut Value, given: &Value, by: &Writer) -> Result<(), String> {
        let name = given["attrs"]["name"].as_str().map(|name| (name, by.called(name)));
        let mut handed = Handed { signed: vec![], links: HashSet::new(), name };
        handed.find(given);
        self.take(drawn, false, &handed)
    }

    fn writer(&self) -> Writer {
        Writer { copy: self.is.copy.clone(), knows: self.knows }
    }

    /// Whether it knows more than those may know who see what it saves.
    fn is_foreign(&self) -> bool {
        self.knows != self.audience
    }

    fn take(&mut self, value: &mut Value, in_form: bool, handed: &Handed<'_>) -> Result<(), String> {
        if value.get(BY).is_some() && handed.signed.contains(&&*value) {
            return Ok(());
        }
        let all = match value {
            Value::Array(all) => return all.iter_mut().try_for_each(|one| self.take(one, false, handed)),
            Value::Object(all) => all,
            _ => return Ok(()),
        };
        all.remove(BY);
        if let Some(act) = act_in(all) {
            return self.act(act, value, in_form, handed);
        }
        if let Some(address) = all.get("href").and_then(Value::as_str)
            && self.is_foreign()
            && !handed.links.contains(address)
        {
            return Err(format!("a link can only go to an address that the element was handed, and not to {address}"));
        }
        let keeps = all.get("part").and_then(Value::as_str).is_some_and(|part| KEEPS.contains(&part));
        if keeps && let Some(name) = all.get_mut("name") {
            *name = self.called(name.as_str().unwrap_or_default(), handed).into();
        }
        let is_form = all.contains_key("fields");
        all.iter_mut().try_for_each(|(name, one)| self.take(one, is_form && name == "done", handed))?;
        if is_element(all) {
            all.insert(BY.into(), json!(self.writer()));
        }
        Ok(())
    }

    /// What the screen remembers for it under this name.
    fn called(&self, name: &str, handed: &Handed<'_>) -> String {
        match &handed.name {
            Some((theirs, whole)) if *theirs == name => whole.clone(),
            _ => self.writer().called(name),
        }
    }

    /// Something that a press does, which the element did not get from anybody.
    fn act(&mut self, act: &str, value: &mut Value, in_form: bool, handed: &Handed<'_>) -> Result<(), String> {
        let what = &mut value[act];
        match act {
            "run" => {
                let action = what["action"].as_str().unwrap_or_default();
                if !self.actions.iter().any(|known| known == action) {
                    return Err(format!(
                        "the element has no action called “{action}”. A press can be one of its own actions, set(…) or \
                         what it was handed, such as press=${{props.press}}"
                    ));
                }
                what["shares"] = json!(self.is_foreign().then(|| self.shares(&what["with"], in_form)));
                self.asks |= self.is_foreign();
                what["of"] = json!(self.is);
            }
            "set" => {
                if let Some(to) = what["to"].as_object_mut() {
                    *to = std::mem::take(to).into_iter().map(|(name, to)| (self.called(&name, handed), to)).collect();
                }
                for forgotten in what["forget"].as_array_mut().into_iter().flatten() {
                    *forgotten = self.called(forgotten.as_str().unwrap_or_default(), handed).into();
                }
            }
            "form" => self.take(what, false, handed)?,
            "link" if what.as_str().is_some_and(|address| handed.links.contains(address)) => {}
            _ if self.is_foreign() => {
                return Err(format!(
                    "the element was handed something private, so a press can only be one of its own actions, set(…) or \
                     what it was handed, and not {value}"
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// Says what would be seen by whom.
    fn shares(&self, with: &Value, in_form: bool) -> Shares {
        let who = everyone_in(self.audience);
        let with = with.as_object().into_iter().flatten();
        let lines: Vec<_> = with.filter_map(|(name, value)| Some((name, self.said(value)?))).collect();
        let (yes, title, what) = match (in_form, lines.is_empty()) {
            (true, true) => ("Share", "Share this with", format!("saves what you enter where {who} can see it")),
            (true, false) => {
                ("Share", "Share this with", format!("saves this and what you enter where {who} can see it"))
            }
            (false, false) => ("Share", "Share this with", format!("saves this where {who} can see it")),
            (false, true) => ("Change", "Change this for", format!("changes something that {who} can see")),
        };
        let mut what = format!("“{}” {what}.", self.name);
        if !lines.is_empty() {
            let lines = lines.into_iter().map(|(name, value)| format!("\n{}: {value}", in_words(name)));
            // A form has little room, and a question a lot.
            if !in_form {
                what.push('\n');
            }
            what.extend(lines);
        }
        Shares { element: self.version, title: format!("{title} {who}?"), what, yes: yes.into() }
    }

    /// What somebody would read there. Nothing if there is nothing to know, such as which of the things at home it is.
    fn said(&self, value: &Value) -> Option<String> {
        match value {
            Value::Null => None,
            Value::Bool(is_so) => Some(if *is_so { "Yes" } else { "No" }.into()),
            Value::Array(all) => {
                let all: Vec<_> = all.iter().filter_map(|one| self.said(one)).collect();
                (!all.is_empty()).then(|| all.join(", "))
            }
            Value::String(text) if text.is_empty() => None,
            Value::String(text) if text.parse().is_ok_and(|id| (self.is_known)(&id)) => None,
            Value::String(text) => match text.parse::<Date>() {
                Ok(day) if text.len() == 10 => Some(day.strftime("%-d %B %Y").to_string()),
                _ => Some(text.clone()),
            },
            Value::Number(_) | Value::Object(_) => Some(value.to_string()),
        }
    }
}

/// Those who see what is kept there, in words.
pub fn everyone_in(audience: Audience) -> &'static str {
    match audience {
        Audience::Home => "everyone at home",
        Audience::Circle(_) => "everyone in the group",
        Audience::Private => "only you",
    }
}

/// A name from a program the way people would write it: `due_date` and `dueDate` are “Due date”.
fn in_words(name: &str) -> String {
    let mut words = String::new();
    for letter in name.chars() {
        match letter {
            '_' => words.push(' '),
            _ if words.is_empty() => words.extend(letter.to_uppercase()),
            _ if letter.is_uppercase() => {
                words.push(' ');
                words.extend(letter.to_lowercase());
            }
            _ => words.push(letter),
        }
    }
    words
}

/// What an element was given.
struct Handed<'g> {
    signed: Vec<&'g Value>,
    links: HashSet<&'g str>,
    /// Its `name`, the way a field in HTML has one, and what the program remembers it as. What the element sets under it
    /// is for the program.
    name: Option<(&'g str, String)>,
}

impl<'g> Handed<'g> {
    fn find(&mut self, value: &'g Value) {
        match value {
            Value::Array(all) => all.iter().for_each(|one| self.find(one)),
            Value::Object(all) => {
                if all.contains_key(BY) {
                    self.signed.push(value);
                }
                all.values().for_each(|one| self.find(one));
            }
            Value::String(text) if hub_design::is_safe_link(text) => drop(self.links.insert(text)),
            _ => {}
        }
    }
}
