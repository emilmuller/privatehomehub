//! People without an account who join a call with a link.
//!
//! The hub knows who asks to join and connects those who were let in, but it must not decide who can listen. So the
//! devices in the call tell each other whom somebody admitted, signed like everything they say, and believe nothing
//! else. One of them, the same one for all, then gives each guest the key.

use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};

use hub_video::Coding;
use uuid::Uuid;

use crate::{keys::Part, ring::Giving};

/// Somebody who opened a link and asked to join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    /// Stands for the key with which their browser receives things, so nobody else can take their place later.
    pub id: Uuid,
    /// What they call themselves. Nobody has checked that.
    pub name: String,
    /// `None` until they connect.
    pub part: Option<Part>,
    pub giving: Giving,
    /// The ways of compressing pictures that their browser can open.
    pub opens: Vec<Coding>,
    /// The hub knows that they were let in.
    pub is_admitted: bool,
}

/// Whom somebody in the call let in, as far as this device knows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Admitted {
    guests: BTreeSet<Uuid>,
    /// Those who were removed. A device that has not heard of it yet does not bring them back.
    removed: BTreeSet<Uuid>,
}

impl Admitted {
    pub fn decide(&mut self, guest: Uuid, is_in: bool) {
        let (here, there) =
            if is_in { (&mut self.guests, &mut self.removed) } else { (&mut self.removed, &mut self.guests) };
        there.remove(&guest);
        here.insert(guest);
    }

    /// Takes over what another device in the call knows.
    pub fn learn(&mut self, guests: impl IntoIterator<Item = Uuid>) {
        self.guests.extend(guests.into_iter().filter(|guest| !self.removed.contains(guest)));
    }

    pub fn has(&self, guest: Uuid) -> bool {
        self.guests.contains(&guest)
    }

    pub fn all(&self) -> Vec<Uuid> {
        self.guests.iter().copied().collect()
    }
}

/// The hub should have heard by then that a guest was let in.
const HEARS: Duration = Duration::from_secs(2);

/// What a device keeps in mind to look after guests. `T` is what they were told about the others.
///
/// Whoever comes should not be able to open what was said before, and whoever leaves nothing that is said later. So
/// there is a new key each time, and until it is there, newcomers wait.
pub struct Hosting<T> {
    present: BTreeSet<Uuid>,
    /// The epoch in which somebody came or left. Its key is not for those who come now.
    changed_in: Option<u64>,
    /// The epoch for which this device asked for another key.
    asked_in: Option<u64>,
    /// The epoch of the key that each guest has, and what they know.
    told: HashMap<Uuid, (u64, T)>,
    admitted: HashMap<Uuid, Instant>,
}

impl<T> Default for Hosting<T> {
    fn default() -> Self {
        Self {
            present: BTreeSet::new(),
            changed_in: None,
            asked_in: None,
            told: HashMap::new(),
            admitted: HashMap::new(),
        }
    }
}

impl<T: PartialEq> Hosting<T> {
    /// Notices who came and who left. Every device does this, because each of them may have to take over.
    pub fn look(&mut self, epoch: u64, present: BTreeSet<Uuid>) {
        if self.present != present {
            self.told.retain(|guest, _| present.contains(guest));
            (self.present, self.changed_in) = (present, Some(epoch));
        }
    }

    /// Whether there has to be another key. Says so once for each key.
    pub fn needs_key(&mut self, epoch: u64) -> bool {
        self.changed_in == Some(epoch) && self.asked_in.replace(epoch) != Some(epoch)
    }

    /// Whether the hub should be told that this guest may come in.
    pub fn admits(&mut self, now: Instant, guest: Uuid) -> bool {
        let is_due = self.admitted.get(&guest).is_none_or(|last| now >= *last + HEARS);
        if is_due {
            self.admitted.insert(guest, now);
        }
        is_due
    }

    /// Whether a guest should hear this, which is remembered.
    pub fn tells(&mut self, guest: Uuid, epoch: u64, what: T) -> bool {
        let known = self.told.get(&guest);
        let may = self.changed_in != Some(epoch) || known.is_some_and(|(has, _)| *has == epoch);
        let is_new = known.is_none_or(|(has, last)| (*has, last) != (epoch, &what));
        if may && is_new {
            self.told.insert(guest, (epoch, what));
        }
        may && is_new
    }

    /// It did not get there.
    pub fn failed(&mut self, guest: Uuid) {
        self.told.remove(&guest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_was_removed_stays_out_until_somebody_lets_them_in_again() {
        let (mut here, guest) = (Admitted::default(), Uuid::new_v4());
        here.learn([guest]);
        assert!(here.has(guest));
        here.decide(guest, false);
        here.learn([guest]);
        assert!(!here.has(guest));
        here.decide(guest, true);
        assert_eq!(here.all(), [guest]);
    }

    #[test]
    fn everybody_who_comes_or_goes_brings_a_new_key() {
        let (mut hosting, one, two) = (Hosting::default(), Uuid::from_u128(1), Uuid::from_u128(2));
        hosting.look(4, [one].into());
        assert!(!hosting.tells(one, 4, "one"), "they could open what was said before");
        assert!(hosting.needs_key(4));
        assert!(!hosting.needs_key(4), "once is enough");
        hosting.look(5, [one].into());
        assert!(!hosting.needs_key(5));
        assert!(hosting.tells(one, 5, "one"));
        assert!(!hosting.tells(one, 5, "one"), "they know");

        hosting.look(5, [one, two].into());
        assert!(!hosting.tells(two, 5, "both"));
        assert!(hosting.tells(one, 5, "both"), "they have this key already");
        assert!(hosting.needs_key(5));
        assert!(hosting.tells(two, 6, "both") && hosting.tells(one, 6, "both"));

        hosting.look(6, [two].into());
        assert!(hosting.needs_key(6));
        assert!(hosting.tells(two, 7, "two"));
        hosting.failed(two);
        assert!(hosting.tells(two, 7, "two"));
    }

    #[test]
    fn the_hub_is_not_told_all_the_time() {
        let (mut hosting, guest, now) = (Hosting::<()>::default(), Uuid::new_v4(), Instant::now());
        assert!(hosting.admits(now, guest));
        assert!(!hosting.admits(now + HEARS / 2, guest));
        assert!(hosting.admits(now + HEARS, guest));
    }
}
