use serde::{Deserialize, Serialize};

use crate::{
    chats::{CHATS, POSITIONS, SIGNALS, Writing},
    house::IN_THE_HOUSE,
    meet::GUESTS,
};

/// Something changed on the hub. Sent to every app the moment it happens.
///
/// It never says what it is now. An app that shows it asks again, and gets what its user may see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// What it is about, such as `people`. For what the AI and the calendar keep, these are the names of the tables.
    /// Nothing here means that everything may have changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topics: Option<Vec<String>>,
}

impl Changed {
    pub const EVERYTHING: Self = Self { topics: None };

    /// Whether somebody who shows one of `topics` has to ask again.
    pub fn concerns(&self, topics: &[&str]) -> bool {
        self.topics.as_ref().is_none_or(|changed| changed.iter().any(|topic| topics.contains(&topic.as_str())))
    }

    /// Whether nothing has changed that the hub works anything else out from. That is so for what people send each other
    /// sealed, which the hub can't open: letters, calls, positions, and that somebody is writing. And for what is in no
    /// table: how the devices of the smart home are connected right now, and what else they say of themselves.
    pub fn is_only_itself(&self) -> bool {
        let is_only_itself = |topic: &String| {
            [CHATS, SIGNALS, POSITIONS, GUESTS].contains(&topic.as_str())
                || Writing::from_topic(topic).is_some()
                || topic.starts_with(IN_THE_HOUSE)
        };
        self.topics.as_ref().is_some_and(|topics| topics.iter().all(is_only_itself))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::house::{HOUSE, NETWORK, inside_topic};

    #[test]
    fn how_a_device_is_connected_changes_nothing_else() {
        let about = |topics: &[&str]| Changed { topics: Some(topics.iter().map(|topic| (*topic).into()).collect()) };
        let inside = inside_topic(uuid::Uuid::nil());
        assert!(about(&[NETWORK, &inside, CHATS]).is_only_itself());
        assert!(!about(&[NETWORK, HOUSE]).is_only_itself(), "an automation or a calendar can depend on a device");
        assert!(!Changed::EVERYTHING.is_only_itself());
    }
}
