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

use hub_protocol::{Audience, screens::OfElement};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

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
    /// What people call it.
    pub name: &'a str,
    /// Its own actions.
    pub actions: &'a [String],
    /// Who has it, and so gets to see what it saves.
    pub audience: Audience,
    /// Who may know what it writes. If those are fewer, it was handed something that the others do not know.
    pub knows: Audience,
    /// That somebody has said yes to what it saves already.
    pub is_allowed: bool,
}

impl Drawer<'_> {
    /// Goes through what the element has drawn after somebody has given it this. The error says what it may not do.
    pub fn own(&self, drawn: &mut Value, given: &Value, by: &Writer) -> Result<(), String> {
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
        self.knows != self.audience && !self.is_allowed
    }

    fn take(&self, value: &mut Value, in_form: bool, handed: &Handed<'_>) -> Result<(), String> {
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
    fn act(&self, act: &str, value: &mut Value, in_form: bool, handed: &Handed<'_>) -> Result<(), String> {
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
                if self.is_foreign() {
                    let asks = [what["confirm"].as_str().map(str::to_owned), Some(self.question(what, in_form))];
                    what["confirm"] = asks.into_iter().flatten().collect::<Vec<_>>().join("\n\n").into();
                }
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
    fn question(&self, run: &Value, in_form: bool) -> String {
        let who = match self.audience {
            Audience::Home => "everyone at home",
            Audience::Circle(_) => "everyone in the group",
            Audience::Private => "you",
        };
        let plain = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        let with =
            run["with"].as_object().into_iter().flatten().map(|(name, value)| format!("{name}: {}", plain(value)));
        let with: Vec<_> = with.collect();
        let what = match (in_form, with.is_empty()) {
            (true, true) => "what you entered",
            (true, false) => "what you entered and this",
            (false, true) => return format!("“{}” changes something that {who} can see.", self.name),
            (false, false) => "this",
        };
        let end = if with.is_empty() { "." } else { ":\n" };
        format!("“{}” shares {what} with {who}{end}{}", self.name, with.join("\n"))
    }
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
