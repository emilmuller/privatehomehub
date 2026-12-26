//! Reading a page that comes from another version.
//!
//! A part of a page says what it is right next to what is in it, so when something in there is unknown, serde cannot say
//! where. One new color would take away everything around it. So this begins with the smallest parts and looks at what is
//! in each of them by itself.

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    design::Node,
    known::mend,
    screens::{Act, Button, Choice, Color, Column, Form, Item, Look, Part, Series, Size, TableRow},
};

impl Look {
    /// Reads a page of which some may be unknown here, and says whether that was all of it.
    pub fn known(mut value: Value) -> Result<(Self, bool), serde_json::Error> {
        let has_empty = leave_empty_out(&mut value);
        if let Ok(look) = Self::deserialize(&value) {
            let is_whole = !has_empty && !has_unknown(&value);
            return Ok((look, is_whole));
        }
        mend_parts(value.get_mut("parts"));
        mend(&mut value).map(|(look, _)| (look, false))
    }

    /// The same for people to look at. If something is left out, the last part says so.
    pub fn from_elsewhere(value: Value) -> Result<Self, serde_json::Error> {
        let (mut look, is_whole) = Self::known(value)?;
        if !is_whole {
            let text = "Some of this can't be shown because this version of the hub doesn't support it";
            look.parts.push(Part::Text { text: text.into(), size: Size::Small, color: Some(Color::Gray) });
        }
        Ok(look)
    }
}

/// For a field with something that may come from another version.
pub(crate) fn from_elsewhere<'de, D: Deserializer<'de>>(from: D) -> Result<Look, D::Error> {
    Look::from_elsewhere(Value::deserialize(from)?).map_err(serde::de::Error::custom)
}

/// Whether there is a part in it that nobody here has heard of.
fn has_unknown(value: &Value) -> bool {
    match value {
        Value::Array(all) => all.iter().any(has_unknown),
        Value::Object(fields) => {
            let is_unknown = fields.get("part").is_some_and(Value::is_string)
                && matches!(Part::deserialize(value), Ok(Part::Unknown));
            is_unknown || ["parts", "inside", "part"].iter().any(|name| fields.get(*name).is_some_and(has_unknown))
        }
        _ => false,
    }
}

/// Takes out the lines of lists in which nothing is known here. They would be empty. Says whether there was one.
fn leave_empty_out(value: &mut Value) -> bool {
    /// How a page gets to its lists.
    const WAYS: [&str; 5] = ["parts", "inside", "part", "columns", "items"];
    let is_empty =
        |item: &Value| item != &json!({}) && Item::deserialize(item).is_ok_and(|item| item == Item::default());
    match value {
        Value::Array(all) => all.iter_mut().map(leave_empty_out).fold(false, |some, one| some | one),
        Value::Object(fields) => {
            let mut some = false;
            if let Some(Value::Array(items)) = fields.get_mut("items") {
                let before = items.len();
                items.retain(|item| !is_empty(item));
                some = items.len() < before;
            }
            for name in WAYS {
                some |= fields.get_mut(name).is_some_and(leave_empty_out);
            }
            some
        }
        _ => false,
    }
}

/// Leaves what can be read.
fn mend_parts(parts: Option<&mut Value>) {
    if let Some(Value::Array(parts)) = parts {
        parts.retain_mut(mend_part);
    }
}

/// Whether anything of it is left.
fn mend_part(part: &mut Value) -> bool {
    if Part::deserialize(&*part).is_ok() {
        return true;
    }
    mend_parts(part.get_mut("parts"));
    mend_inside(part);
    match part["part"].as_str() {
        Some("button") => _ = mend::<Button>(part),
        Some("form") => _ = mend::<Form>(part),
        Some("design") => {
            // A box in a design has another field with that name.
            part["part"] = Value::Null;
            _ = mend::<Node>(part);
            part["part"] = "design".into();
        }
        Some("board") => mend_each::<Column>(part, "columns"),
        Some(_) => {
            mend_each::<Item>(part, "items");
            mend_each::<TableRow>(part, "rows");
            mend_each::<Series>(part, "series");
            mend_each::<Choice>(part, "options");
            mend_field::<Act>(part, "press");
            mend_field::<Button>(part, "button");
        }
        None => return false,
    }
    // Words that only say how something looks, such as a color.
    for name in ["color", "size"] {
        if Part::deserialize(&*part).is_err()
            && let Some(fields) = part.as_object_mut()
        {
            fields.remove(name);
        }
    }
    Part::deserialize(&*part).is_ok()
}

/// The parts in the boxes of a design.
fn mend_inside(node: &mut Value) {
    if let Some(Value::Array(inside)) = node.get_mut("inside") {
        for node in inside {
            mend_inside(node);
            if let Some(fields) = node.as_object_mut()
                && fields.get_mut("part").is_some_and(|part| !mend_part(part))
            {
                fields.remove("part");
            }
        }
    }
}

fn mend_each<T: DeserializeOwned>(part: &mut Value, name: &str) {
    if let Some(Value::Array(all)) = part.get_mut(name) {
        all.retain_mut(|one| mend::<T>(one).is_ok());
    }
}

fn mend_field<T: DeserializeOwned>(part: &mut Value, name: &str) {
    if let Some(fields) = part.as_object_mut()
        && fields.get_mut(name).is_some_and(|field| !field.is_null() && mend::<T>(field).is_err())
    {
        fields.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_new_thing_does_not_take_the_page_away() {
        let run = json!({ "run": { "action": "tick" } });
        let page = json!({ "parts": [
            { "part": "card", "color": "infrared", "title": "Shopping", "parts": [
                { "part": "list", "items": [
                    { "title": "Milk", "check": run, "color": "red" },
                    { "title": "Bread", "color": "infrared", "press": { "beam": "up" }, "check": run },
                    { "title": { "en": "Cheese" }, "color": "red" },
                ] },
                { "part": "hologram", "of": "milk" },
            ] },
            { "part": "button", "label": "Beam", "press": { "beam": "up" } },
            { "part": "button", "label": "Tick", "press": run, "undo": { "beam": "down" } },
            { "part": "chart", "kind": "radar", "labels": [], "series": [] },
            { "part": "design", "inside": [
                { "words": [{ "text": "Hi", "color": 7.5 }] },
                { "part": { "part": "text", "text": "Hello", "color": "infrared" } },
            ] },
            { "part": "form", "fields": [{ "name": "a", "kind": "smell" }, { "name": "b" }], "done": run },
        ], "state": { "tab": "all" }, "mood": "good" });
        let (look, is_whole) = Look::known(page).unwrap();
        assert!(!is_whole);
        let [Part::Card { title, color: None, parts, .. }, Part::Button(tick), Part::Design(design), Part::Form(form)] =
            &look.parts[..]
        else {
            panic!("{:#?}", look.parts)
        };
        assert_eq!((title.as_deref(), tick.label.as_str(), tick.undo.is_none()), (Some("Shopping"), "Tick", true));
        let [Part::List { items, .. }, Part::Unknown] = &parts[..] else { panic!("{parts:#?}") };
        let [milk, bread, _] = &items[..] else { panic!("{items:#?}") };
        assert!(milk.color.is_some() && milk.check.is_some());
        assert!(bread.title == "Bread" && bread.press.is_none() && bread.check.is_some());
        assert_eq!(design.inside[0].words[0].text, "Hi");
        assert!(matches!(design.inside[1].part.as_deref(), Some(Part::Text { text, .. }) if text == "Hello"));
        assert_eq!(form.fields.len(), 2);
        assert_eq!(look.state["tab"], "all");
    }

    #[test]
    fn a_page_that_is_known_is_whole() {
        let known = json!({ "parts": [{ "part": "text", "text": "Hi", "since": 2 }] });
        assert!(Look::known(known).unwrap().1);
        let unknown = json!({ "parts": [{ "part": "row", "parts": [{ "part": "hologram" }] }] });
        assert!(!Look::known(unknown).unwrap().1);
        assert!(Look::known(json!("a page")).is_err());
    }

    #[test]
    fn nothing_known_is_no_empty_line() {
        let list = json!({ "part": "list", "items": [{ "title": "Milk" }, { "io.github.anna.scan": "4006381" }] });
        let board = json!({ "part": "board", "columns": [{ "title": "Now", "items": [{ "scan": 1 }] }] });
        let (look, is_whole) = Look::known(json!({ "parts": [list, { "part": "card", "parts": [board] }] })).unwrap();
        assert!(!is_whole);
        let [Part::List { items, .. }, Part::Card { parts, .. }] = &look.parts[..] else { panic!("{look:?}") };
        assert_eq!((items.len(), items[0].title.as_str()), (1, "Milk"));
        assert!(matches!(&parts[..], [Part::Board { columns }] if columns[0].items.is_empty()));
        assert!(Look::known(json!({ "parts": [{ "part": "list", "items": [{ "title": "Milk" }] }] })).unwrap().1);
    }
}
