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
    /// Those of them where only something measured is another number now, such as a temperature, which happens every few
    /// seconds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measured: Vec<String>,
}

/// How much somebody has to do who shows things that anything can matter to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Extent {
    /// Nothing has changed that the hub works anything else out from, see [`Changed::reach`].
    OnlyItself,
    /// Only something measured is another number. It is enough to look once in a while.
    Measured,
    /// Anything can be different now.
    Anything,
}

impl Changed {
    pub const EVERYTHING: Self = Self { topics: None, measured: Vec::new() };

    /// Whether somebody who shows one of `topics` has to ask again.
    pub fn concerns(&self, topics: &[&str]) -> bool {
        self.topics.as_ref().is_none_or(|changed| changed.iter().any(|topic| topics.contains(&topic.as_str())))
    }

    /// What else this can change.
    ///
    /// Nothing for what people send each other sealed, which the hub can't open: letters, calls, positions, and that
    /// somebody is writing. And nothing for what is in no table: how the devices of the smart home are connected right now,
    /// and what else they say of themselves.
    pub fn extent(&self) -> Extent {
        let extent = |topic: &String| {
            let is_only_itself = [CHATS, SIGNALS, POSITIONS, GUESTS].contains(&topic.as_str())
                || Writing::from_topic(topic).is_some()
                || topic.starts_with(IN_THE_HOUSE);
            match () {
                () if is_only_itself => Extent::OnlyItself,
                () if self.measured.contains(topic) => Extent::Measured,
                () => Extent::Anything,
            }
        };
        let Some(topics) = &self.topics else { return Extent::Anything };
        topics.iter().map(extent).max().unwrap_or(Extent::OnlyItself)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::house::{HOUSE, NETWORK, inside_topic};

    #[test]
    fn how_a_device_is_connected_changes_nothing_else() {
        let names = |topics: &[&str]| topics.iter().map(|topic| String::from(*topic)).collect::<Vec<_>>();
        let about = |topics: &[&str]| Changed { topics: Some(names(topics)), ..Changed::EVERYTHING };
        let inside = inside_topic(uuid::Uuid::nil());
        assert_eq!(about(&[NETWORK, &inside, CHATS]).extent(), Extent::OnlyItself);
        assert_eq!(
            about(&[NETWORK, HOUSE]).extent(),
            Extent::Anything,
            "an automation or a calendar can depend on a device"
        );
        assert_eq!(Changed::EVERYTHING.extent(), Extent::Anything);

        let warmer = |topics: &[&str]| Changed { measured: names(&[HOUSE]), ..about(topics) };
        assert_eq!(warmer(&[NETWORK, HOUSE]).extent(), Extent::Measured);
        assert_eq!(warmer(&[HOUSE, "events"]).extent(), Extent::Anything);
        assert!(warmer(&[HOUSE]).concerns(&[HOUSE]), "whoever shows the device looks right away");
    }
}
