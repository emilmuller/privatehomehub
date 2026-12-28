//! Whether the owner could restore the hub at all.
//!
//! Every backup is sealed with the recovery key. The hub has it, but when somebody needs it, the hub is gone. The same
//! goes for the passwords of the services with backups. So the hub asks for the end of the owner's own copy, and says so
//! everywhere until it has seen that.

use hub_live::To;
use hub_protocol::{KeyCopy, NewBackup, PlaceConfig, RecoveryKey, Secret, notices::NOTICES};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Backups, TOPIC,
    settings::{Settings, Target},
};

/// The owner has shown that they have a copy.
#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    pub at: Timestamp,
    /// The backups that there were then.
    pub places: Vec<Uuid>,
}

impl Settings {
    /// Backups that need more than the key, and that the owner's copy knows nothing about.
    fn lacking(&self) -> impl Iterator<Item = &Target> {
        let known = self.saved.as_ref().map_or(&[][..], |saved| &saved.places);
        let on_a_disk = |target: &Target| matches!(target.place, PlaceConfig::Folder(_));
        self.targets.iter().filter(move |target| !on_a_disk(target) && !known.contains(&target.id))
    }

    pub fn key_copy(&self) -> KeyCopy {
        let lacks = self.lacking().map(|target| target.name.clone()).collect();
        KeyCopy { saved_at: self.saved.as_ref().map(|saved| saved.at), lacks }
    }

    /// Since when there is a backup that the owner may not be able to restore.
    pub fn unsaved_since(&self) -> Option<Timestamp> {
        match self.saved {
            Some(_) => self.lacking().filter_map(Target::added).min(),
            None => self.targets.iter().filter_map(Target::added).min(),
        }
    }

    /// The owner has just typed the recovery key, or its end.
    pub fn note_copy(&mut self, at: Timestamp, places: impl IntoIterator<Item = Uuid>) {
        let mut known = self.saved.take().map(|saved| saved.places).unwrap_or_default();
        known.extend(places);
        known.retain(|id| self.targets.iter().any(|target| target.id == *id));
        known.sort();
        known.dedup();
        self.saved = Some(Saved { at, places: known });
    }
}

impl Backups {
    /// Everything it takes to restore the hub from any of its backups.
    pub fn recovery_key(&self) -> RecoveryKey {
        let places = self.settings().targets.iter().map(Target::to_add).collect();
        RecoveryKey { key: Secret::new(self.0.key.reveal().as_str()), places }
    }

    /// Notes that the owner has a copy of the recovery key, if this is the end of it.
    pub fn check_copy(&self, ending: &str) -> anyhow::Result<bool> {
        if !self.0.key.ends_with(ending) {
            return Ok(false);
        }
        {
            let mut settings = self.settings();
            let places: Vec<Uuid> = settings.targets.iter().map(|target| target.id).collect();
            settings.note_copy(Timestamp::now(), places);
            settings.save(&self.0.data)?;
        }
        self.0.live.tell(To::Everyone, TOPIC);
        self.0.live.tell(To::Everyone, NOTICES);
        Ok(true)
    }
}

impl Target {
    /// What somebody would enter to add it again.
    fn to_add(&self) -> NewBackup {
        NewBackup { name: self.name.clone(), place: self.place.clone() }
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::{Folder, WebDav};

    use super::*;

    #[test]
    fn a_copy_is_only_good_for_the_backups_it_knows() {
        let disk = Target::new("Disk".into(), PlaceConfig::Folder(Folder { path: "/media/disk".into() }));
        let box_at = |url: &str| {
            let dav =
                WebDav { url: url.into(), username: "u1".into(), password: Secret::new("p"), prefix: String::new() };
            Target::new("Box".into(), PlaceConfig::WebDav(dav))
        };
        let (first, second) = (box_at("https://one.example"), box_at("https://two.example"));
        let mut settings = Settings { targets: vec![disk.clone(), first.clone()], ..Settings::default() };
        assert_eq!(settings.key_copy(), KeyCopy { saved_at: None, lacks: vec!["Box".into()] });
        assert!(settings.unsaved_since().is_some());

        let now = Timestamp::now();
        settings.note_copy(now, [disk.id, first.id]);
        assert_eq!(settings.key_copy(), KeyCopy { saved_at: Some(now), lacks: vec![] });
        assert_eq!(settings.unsaved_since(), None);
        // Nobody needs to know more than the key to use another disk.
        settings.targets.push(Target::new("Blue disk".into(), disk.place));
        assert_eq!(settings.unsaved_since(), None);
        settings.targets.push(second.clone());
        assert_eq!(settings.key_copy().lacks, ["Box"]);
        assert!(settings.unsaved_since().is_some());

        // What is gone from the hub needs no place on paper.
        settings.targets.retain(|target| target.id != first.id);
        settings.note_copy(now, [second.id]);
        assert_eq!(settings.saved.unwrap().places.len(), 2);
    }
}
