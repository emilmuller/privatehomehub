//! What another home says, read by one that may be older, newer or somebody's own version.
//!
//! Homes are never all on the same version, so whoever reads takes what it knows and leaves the rest alone. The rules for
//! that are in `docs/between-homes.md`. This is the half of them that every reader needs:
//!
//! - [`known`] reads something and cuts out what this version cannot read, instead of refusing all of it.
//! - [`List`] is what every list between homes looks like. One entry that nobody here can read does not hide the others,
//!   and it can be continued or say more about itself one day.
//! - [`is_name`] is about names of features, so that two people who add something never choose the same one.
//! - [`Extra`] is something new inside a post or a message, with words for everybody who does not know it.
//!
//! It is for what somebody says about how things are. What somebody wants done is read as it stands or not at all, because
//! half of a wish can be another wish.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use serde_path_to_error::{Path, Segment};

/// What a newer version says about something. It stays there when this one changes something else.
pub type More = Map<String, Value>;

/// How much is cut out of one thing before nothing is left worth reading.
const MOST_CUTS: usize = 32;

/// Reads something of which some may be unknown here, and says whether that was all of it. Whatever cannot be read is cut
/// out: a field, an entry of a list, or what they are in if it makes no sense without them.
pub fn known<T: DeserializeOwned>(mut value: Value) -> Result<(T, bool), serde_json::Error> {
    mend(&mut value)
}

/// Like [`known`], and leaves in `value` what could be read.
pub(crate) fn mend<T: DeserializeOwned>(value: &mut Value) -> Result<(T, bool), serde_json::Error> {
    for cuts in 0..=MOST_CUTS {
        let error = match serde_path_to_error::deserialize(&*value) {
            Ok(read) => return Ok((read, cuts == 0)),
            Err(error) => error,
        };
        if cuts == MOST_CUTS || !cut(value, error.path()) {
            return Err(error.into_inner());
        }
    }
    unreachable!("the last cut returns")
}

/// Takes away what is at the end of the path, or as close to it as there is something.
fn cut(value: &mut Value, path: &Path) -> bool {
    let mut path: Vec<&Segment> = path.iter().collect();
    while let Some(last) = path.pop() {
        let place = path.iter().try_fold(&mut *value, |value, step| at(value, step));
        let is_cut = match (place, last) {
            (Some(Value::Array(all)), Segment::Seq { index }) if *index < all.len() => {
                all.remove(*index);
                true
            }
            (Some(Value::Object(all)), Segment::Map { key } | Segment::Enum { variant: key }) => {
                all.remove(key).is_some()
            }
            _ => false,
        };
        if is_cut {
            return true;
        }
    }
    false
}

fn at<'a>(value: &'a mut Value, step: &Segment) -> Option<&'a mut Value> {
    match step {
        Segment::Seq { index } => value.get_mut(index),
        Segment::Map { key } | Segment::Enum { variant: key } => value.get_mut(key),
        Segment::Unknown => None,
    }
}

/// For a field with a list that can have entries from other versions: those that can be read.
pub fn all_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(from: D) -> Result<Vec<T>, D::Error> {
    let all = Vec::<Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|one| known(one).ok()).map(|(one, _)| one).collect())
}

/// Several things that one home tells another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound(deserialize = "T: DeserializeOwned"))]
pub struct List<T> {
    #[serde(deserialize_with = "all_known")]
    pub items: Vec<T>,
    /// Set if there are more. Whoever asks the same again with `after` set to this gets the next ones. What it means is up
    /// to the home that said it, and so is how many come at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

impl<T> List<T> {
    pub fn whole(items: Vec<T>) -> Self {
        Self { items, next: None }
    }
}

impl<T> FromIterator<T> for List<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self::whole(items.into_iter().collect())
    }
}

/// Something in a post or a message that not every version knows, such as a poll. One that knows the name shows `data` the
/// way it likes, and everybody else reads `text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    /// The [`crate::homes::Feature`] it belongs to, see [`is_name`].
    pub name: String,
    /// What it is or says, for people who cannot see it any other way.
    pub text: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

impl Extra {
    /// How many of them one thing can have.
    pub const MOST: usize = 10;
    const LONGEST_TEXT: usize = 2000;
    /// As JSON. What is larger is a file.
    const LONGEST_DATA: usize = 32 * 1024;

    /// Those from somewhere else that are worth keeping.
    pub fn checked(all: Vec<Self>) -> Vec<Self> {
        let is_fine = |extra: &Self| {
            let has_words = (1..=Self::LONGEST_TEXT).contains(&extra.text.trim().chars().count());
            is_name(&extra.name) && has_words && extra.data.to_string().len() <= Self::LONGEST_DATA
        };
        all.into_iter().filter(is_fine).take(Self::MOST).collect()
    }
}

/// Whether something can be called this. Names without a dot belong to the specification. Everybody else begins with a
/// domain that is theirs, the other way round, such as `io.github.anna.recipes`. So names never collide, and nothing has to
/// be renamed when somebody's own feature becomes a part of the specification.
pub fn is_name(name: &str) -> bool {
    const LONGEST: usize = 100;
    let is_part = |part: &str| {
        let is_fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-');
        !part.is_empty() && part.chars().all(is_fine) && !part.starts_with(['_', '-'])
    };
    name.len() <= LONGEST && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.split('.').all(is_part)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Color {
        Red,
        Of(u8),
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Pen {
        name: String,
        #[serde(default)]
        color: Option<Color>,
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Case {
        size: u32,
        pens: Vec<Pen>,
    }

    fn pen(name: &str, color: Option<Color>) -> Pen {
        Pen { name: name.into(), color }
    }

    #[test]
    fn only_what_is_unknown_is_left_out() {
        let case = json!({ "size": 3, "io.github.anna.smell": "roses", "pens": [
            { "name": "a", "color": "red" },
            { "name": "b", "color": "infrared" },
            { "name": { "en": "c" }, "color": "red" },
            { "name": "d", "color": { "of": "seven" } },
            { "name": "e", "color": { "of": 7 }, "cap": true },
            "f",
        ] });
        let pens = vec![pen("a", Some(Color::Red)), pen("b", None), pen("d", None), pen("e", Some(Color::Of(7)))];
        assert_eq!(known::<Case>(case).unwrap(), (Case { size: 3, pens }, false));
        assert_eq!(known(json!({ "size": 1, "pens": [], "lid": 1 })).unwrap(), (Case { size: 1, pens: vec![] }, true));
        assert!(known::<Case>(json!({ "size": "large", "pens": [] })).is_err());
        assert!(known::<Case>(json!("a case")).is_err());
    }

    #[test]
    fn a_long_list_can_be_full_of_unknown_things() {
        let odd = json!({ "kind": "org.example.new" });
        let items: Vec<Value> =
            (0..5000).map(|i| if i % 100 == 0 { json!({ "name": i.to_string() }) } else { odd.clone() }).collect();
        let list: List<Pen> = serde_json::from_value(json!({ "items": items, "next": "7", "total": 9 })).unwrap();
        assert_eq!((list.items.len(), list.next.as_deref()), (50, Some("7")));
        // One thing that is unknown through and through is given up.
        assert!(known::<Case>(json!({ "size": 1, "pens": items })).is_err());
    }

    #[test]
    fn extras_have_words_for_everybody() {
        let extra = |name: &str, text: &str, data: Value| Extra { name: name.into(), text: text.into(), data };
        let poll = extra("io.github.anna.polls", "Poll: pizza or tacos?", json!({ "options": ["pizza", "tacos"] }));
        let all = vec![
            extra("io.github.anna.polls", " ", json!(1)),
            extra("No name", "Something", json!(1)),
            extra("io.github.anna.polls", "Large", json!("a".repeat(40_000))),
            poll.clone(),
        ];
        assert_eq!(Extra::checked(all), [poll.clone()]);
        assert_eq!(Extra::checked(vec![poll; 50]).len(), Extra::MOST);
    }

    #[test]
    fn names() {
        for name in ["photos", "chats_2", "io.github.anna.recipes", "org.example.a-b_c"] {
            assert!(is_name(name), "{name}");
        }
        let long = "a".repeat(101);
        for name in ["", "Photos", "a..b", ".a", "a.", "a b", "a/b", "-a", "7up", "é", long.as_str()] {
            assert!(!is_name(name), "{name}");
        }
    }
}
