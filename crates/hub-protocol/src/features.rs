//! What somebody wanted that neither the app nor the assistant can do yet. It is kept until somebody builds it.

use std::fmt;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Audience;

/// The topic of these, which is also their table in the databases.
pub const FEATURES: &str = "feature_requests";

/// Something that is missing. Whoever is not in the audience cannot tell that somebody asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureRequest {
    pub id: Uuid,
    pub audience: Audience,
    /// Such as `Start the robot vacuum`.
    pub title: String,
    /// What cannot be done today.
    pub missing: String,
    /// How it could work. Can be empty.
    pub idea: String,
    pub state: FeatureState,
    /// What came of it, such as the line of the release notes that it is in. Can be empty.
    pub answer: String,
    /// Since when it is no longer open.
    pub settled_at: Option<Timestamp>,
    /// Every time that it came up, the latest first.
    pub reasons: Vec<Reason>,
    /// Where it is on GitHub, once somebody put it there.
    pub on_github: Option<OnGitHub>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureState {
    #[default]
    Open,
    /// It is built, but not in the version that this hub runs.
    Coming,
    Done,
    /// Nobody is going to build it.
    Declined,
}

impl FeatureState {
    pub fn is_settled(self) -> bool {
        matches!(self, Self::Done | Self::Declined)
    }
}

/// One time that somebody wanted it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub at: Timestamp,
    /// What they said, or what the assistant was doing.
    pub words: String,
    pub person: Option<Uuid>,
    /// The conversation with the assistant in which it came up. Only the one who had it can open it.
    pub conversation: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "is")]
pub enum OnGitHub {
    /// Somebody went to GitHub with it. Only they know whether they created the issue there, and the hub is looking for it.
    Expected {
        since: Timestamp,
    },
    Issue {
        number: u64,
        url: String,
    },
}

/// Everything that whoever is signed in may see, and where it can go.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Features {
    pub requests: Vec<FeatureRequest>,
    /// The project on GitHub that this hub gets its new versions from, such as `anna/homehub`. Without one, requests stay
    /// at home.
    pub repository: Option<String>,
}

/// What somebody writes about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditFeature {
    pub title: String,
    pub missing: String,
    #[serde(default)]
    pub idea: String,
    /// Only for a new one. Sharing is what changes it later.
    #[serde(default)]
    pub audience: Audience,
}

impl EditFeature {
    pub const LONGEST_TITLE: usize = 120;
    pub const LONGEST_TEXT: usize = 2000;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleFeature {
    pub state: FeatureState,
}

/// An issue as it would be on GitHub. Nothing has been sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueDraft {
    pub title: String,
    pub body: String,
    /// What should not be in there by accident.
    pub private: Vec<PrivateWord>,
}

/// The text that somebody has read and wants to send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewIssue {
    pub title: String,
    pub body: String,
}

/// Where the person creates it. The page is filled in, and nothing is public before they press the button there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuePage {
    pub url: String,
}

/// An issue that somebody else has created already.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownIssue {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub is_open: bool,
}

/// Follows an issue that is there already, or none any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowIssue {
    pub number: Option<u64>,
}

/// Something that says who lives here or where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateWord {
    pub word: String,
    pub is: PrivateKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivateKind {
    /// The name of someone at home.
    Name,
    /// The name of another home that this one is connected with.
    Home,
    /// A part of the address of the home.
    Address,
    Email,
    Phone,
}

/// Such as “Leo, the name of someone at home”.
impl fmt::Display for PrivateWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.is {
            PrivateKind::Name => "the name of someone at home",
            PrivateKind::Home => "the name of another home",
            PrivateKind::Address => "a part of your address",
            PrivateKind::Email => "an email address",
            PrivateKind::Phone => "a phone number",
        };
        write!(f, "{}, {what}", self.word)
    }
}

/// The private details in a text that is about to become public, in the order in which they are there: those of `known`,
/// and whatever looks like an email address or a phone number.
pub fn private_in(text: &str, known: &[PrivateWord]) -> Vec<PrivateWord> {
    let lower = text.to_lowercase();
    let is_whole = |at: usize, long: usize| {
        let before = lower[..at].chars().next_back();
        let after = lower[at + long..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    };
    let mut found: Vec<(usize, PrivateWord)> = Vec::new();
    for one in known {
        let word = one.word.to_lowercase();
        if word.is_empty() {
            continue;
        }
        if let Some((at, _)) = lower.match_indices(&word).find(|(at, _)| is_whole(*at, word.len())) {
            found.push((at, one.clone()));
        }
    }
    let mut at = 0;
    for piece in lower.split(|c: char| c.is_whitespace() || "()[]<>,;\"“”".contains(c)) {
        let word = piece.trim_matches(['.', ':', '!', '?', '\'']);
        let is_email = word
            .split_once('@')
            .is_some_and(|(who, host)| !who.is_empty() && host.contains('.') && !host.starts_with('.'));
        if is_email {
            found.push((at, PrivateWord { word: word.into(), is: PrivateKind::Email }));
        }
        at += piece.len() + 1;
    }
    found.extend(phone_numbers(&lower));
    found.sort_by_key(|(at, _)| *at);
    let mut words: Vec<PrivateWord> = Vec::new();
    for (_, word) in found {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words
}

/// Eight digits or more, with nothing but what people put between them. A date or a version is shorter.
fn phone_numbers(text: &str) -> Vec<(usize, PrivateWord)> {
    let mut found = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    let mut end = |run: Option<(usize, usize)>| {
        let Some((from, until)) = run else { return };
        let number = &text[from..until];
        let digits = number.chars().filter(char::is_ascii_digit).count();
        // Such as 2026-12-26, with or without a time.
        let is_date = number.len() >= 10 && number.as_bytes()[4] == b'-' && number.as_bytes()[7] == b'-';
        if (8..=15).contains(&digits) && !is_date {
            found.push((from, PrivateWord { word: number.into(), is: PrivateKind::Phone }));
        }
    };
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        run = match run {
            Some((from, _)) if c.is_ascii_digit() => Some((from, at + 1)),
            Some(run) if " -()./".contains(c) && !(c == ' ' && before == ' ') => Some(run),
            Some(run) => {
                end(Some(run));
                None
            }
            None if c.is_ascii_digit() && !before.is_alphanumeric() => {
                let from = if before == '+' { at - 1 } else { at };
                Some((from, at + 1))
            }
            None => None,
        };
        before = c;
    }
    end(run);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_details_are_found() {
        let known = [("Leo", PrivateKind::Name), ("Storgata", PrivateKind::Address)]
            .map(|(word, is)| PrivateWord { word: word.into(), is });
        let found =
            |text: &str| -> Vec<String> { private_in(text, &known).into_iter().map(|private| private.word).collect() };
        assert_eq!(found("Let leo's alarm ring in Storgata 12"), ["Leo", "Storgata"]);
        assert!(found("Leopards and galileo").is_empty());
        assert_eq!(
            found("Write to (anna.b@post.example). Or call +45 20 12 34 56!"),
            ["anna.b@post.example", "+45 20 12 34 56"]
        );
        assert!(found("Since 2026-12-26, in version 0.4.0, 1000 photos at @home").is_empty());
        assert_eq!(found("Æøå 20123456, Leo"), ["20123456", "Leo"]);
    }
}
