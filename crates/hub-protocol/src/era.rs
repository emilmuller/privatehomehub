use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The life of a hub from when it was set up or restored until it is restored the next time.
///
/// A restored hub does not know what happened after its backup was made. Apps, synced folders and other homes still do.
/// So whoever remembers something about a hub remembers the era with it, and when the hub says another one, they know
/// that what they gave it last may be lost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Era {
    pub id: Uuid,
    pub since: Timestamp,
    /// The eras before this one, the oldest first.
    #[serde(default)]
    pub before: Vec<PastEra>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastEra {
    pub id: Uuid,
    /// When the backup was made from which the next era began. What happened later is lost.
    pub until: Timestamp,
}

impl Era {
    /// The first era of a new hub.
    pub fn first() -> Self {
        Self { id: Uuid::new_v4(), since: Timestamp::now(), before: Vec::new() }
    }

    /// The era that begins when this hub is restored from a backup made at that moment.
    pub fn after_restore(self, made: Timestamp) -> Self {
        let mut before = self.before;
        before.push(PastEra { id: self.id, until: made });
        Self { id: Uuid::new_v4(), since: Timestamp::now(), before }
    }

    /// From when on something that the hub learned in another era is lost. `None` if nothing is, because it is still the
    /// same era. The hub knows nothing at all of an era that is not one of its own.
    pub fn lost_since(&self, era: Uuid) -> Option<Timestamp> {
        if era == self.id {
            return None;
        }
        // Whatever came between two restores is lost as well, so the first one after that era counts.
        Some(self.before.iter().find(|past| past.id == era).map_or(Timestamp::MIN, |past| past.until))
    }

    /// Whether this hub may have known something at that moment that it does not know any more.
    pub fn has_lost(&self, at: Timestamp) -> bool {
        at < self.since && self.before.iter().any(|past| past.until <= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_since_the_backup_is_lost() {
        let at = |second| Timestamp::from_second(second).unwrap();
        let first = Era::first();
        let second = first.clone().after_restore(at(100));
        let third = second.clone().after_restore(at(300));
        assert_eq!(third.lost_since(third.id), None);
        assert_eq!(third.lost_since(second.id), Some(at(300)));
        assert_eq!(third.lost_since(first.id), Some(at(100)));
        // Restored from the same backup once more.
        let other = first.clone().after_restore(at(100));
        assert_eq!(other.lost_since(second.id), Some(Timestamp::MIN));
        assert!(third.has_lost(at(100)) && !third.has_lost(at(99)));
        assert!(!third.has_lost(Timestamp::now()) && !first.has_lost(at(100)));
    }
}
