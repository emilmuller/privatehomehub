//! What a child account needs permission for, and who asked for what.
//!
//! The people who manage a child decide. They set a rule for each [`ChildArea`]. Where the rule is to ask first, the hub
//! makes a [`ChildRequest`] as soon as the child tries something, and refuses it until one of them allows it.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Permissions or requests of a child changed, for the child and whoever manages it.
pub const PERMISSIONS: &str = "child-permissions";

/// What a rule is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildArea {
    /// Chats and calls with people outside the home.
    Contacts,
    /// Showing something to people outside the home.
    Sharing,
    /// Mailboxes and other accounts, connectors, skills from the internet and apps that somebody else made.
    Connections,
    /// What the assistant does on websites: signing in, ordering, sending a form.
    Websites,
    /// Locks, alarms and whatever else needs care in the house.
    Devices,
    /// Something that a later hub knows about.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildRule {
    #[default]
    Ask,
    Allow,
    Deny,
}

/// How long a yes counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lasts {
    /// For this one time.
    Once,
    /// For [`HOURS`], because it takes several steps.
    Hours,
    /// Until somebody who manages the child changes it. A no counts for as long.
    Always,
}

/// How long a yes that is not for good counts, and after how long the child can ask again after a no.
pub const HOURS: i64 = 24;

/// Everything about the permissions of one child, as the child and whoever manages it see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildPermissions {
    pub person: Uuid,
    pub rules: Vec<AreaRule>,
    /// Those that wait and those with an answer that still counts, the newest first.
    pub requests: Vec<ChildRequest>,
    /// When the assistant told whoever manages the child that it needs help, the newest first. Only for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alerts: Vec<ChildAlert>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildAlert {
    pub id: Uuid,
    /// Why, and what to do now. Never what the child said.
    pub text: String,
    pub at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaRule {
    pub area: ChildArea,
    pub rule: ChildRule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildRequest {
    pub id: Uuid,
    pub area: ChildArea,
    /// What the child wants to do, for after "Leo wants to", such as `chat with Oskar Hansen`.
    pub what: String,
    /// What else there is to know about it. Often nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub details: String,
    pub lasts: Lasts,
    pub at: Timestamp,
    /// Nothing for as long as it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<ChildAnswer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildAnswer {
    pub is_allowed: bool,
    /// The person who decided, if they still have an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Uuid>,
    pub at: Timestamp,
    /// Until when it counts, or nothing if it counts until there is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetChildRule {
    pub rule: ChildRule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerChild {
    pub is_allowed: bool,
}

impl ChildArea {
    /// The ones that this version knows, in the order that people see.
    pub const ALL: [Self; 5] = [Self::Contacts, Self::Sharing, Self::Connections, Self::Websites, Self::Devices];

    pub fn title(self) -> &'static str {
        match self {
            Self::Contacts => "Contact with people outside your home",
            Self::Sharing => "Sharing outside your home",
            Self::Connections => "Connecting accounts and apps",
            Self::Websites => "Assistant on websites",
            Self::Devices => "Locks and alarms",
            Self::Other => "Other",
        }
    }

    pub fn details(self) -> &'static str {
        match self {
            Self::Contacts => "Chats and calls with people in other homes and with guests",
            Self::Sharing => "Photos, files, calendars and posts for other homes",
            Self::Connections => "Mailboxes, calendars, connectors, skills and AI models",
            Self::Websites => "Signing in, ordering and sending forms",
            Self::Devices => "Smart home devices that need confirmation",
            Self::Other => "",
        }
    }
}

impl ChildRule {
    pub const ALL: [Self; 3] = [Self::Ask, Self::Allow, Self::Deny];

    pub fn title(self) -> &'static str {
        match self {
            Self::Ask => "Ask first",
            Self::Allow => "Allowed",
            Self::Deny => "Not allowed",
        }
    }
}

impl Lasts {
    /// On the button with which somebody says yes.
    pub fn allow(self) -> &'static str {
        match self {
            Self::Once => "Allow once",
            Self::Hours => "Allow for 24 hours",
            Self::Always => "Allow",
        }
    }
}

impl ChildPermissions {
    pub fn rule(&self, area: ChildArea) -> ChildRule {
        self.rules.iter().find(|rule| rule.area == area).map(|rule| rule.rule).unwrap_or_default()
    }

    /// What somebody still has to answer.
    pub fn waiting(&self) -> impl Iterator<Item = &ChildRequest> {
        self.requests.iter().filter(|request| request.answer.is_none())
    }

    /// What was allowed and still is.
    pub fn allowed(&self) -> impl Iterator<Item = &ChildRequest> {
        self.requests.iter().filter(|request| request.is_allowed())
    }
}

impl ChildRequest {
    pub fn is_allowed(&self) -> bool {
        self.answer.is_some_and(|answer| answer.is_allowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_app_reads_what_it_does_not_know() {
        let rule: AreaRule = serde_json::from_str(r#"{ "area": "spending", "rule": "ask" }"#).unwrap();
        assert_eq!(rule.area, ChildArea::Other);
    }
}
