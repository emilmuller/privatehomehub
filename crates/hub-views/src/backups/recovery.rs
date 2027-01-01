//! The recovery key, with everything else that somebody needs on the day the hub breaks. They may not have used any of
//! this for years, and there is no hub to ask.

use std::fmt::Write;

use hub_protocol::{BackupOverview, PlaceConfig, RecoveryKey};
use hub_words::listed;

use super::services::sign_in;
use crate::paper::Sheet;

/// What it is called everywhere, so that nobody takes it for a code to an account.
pub const TITLE: &str = "Recovery key for your backups";

/// What the owner should keep somewhere else than on the hub.
pub struct Recovery {
    /// Whose hub it is.
    home: String,
    pub key: String,
    /// How to sign in to every service with a backup.
    services: Vec<(String, Vec<(&'static str, String)>)>,
    /// What the disks with a backup are called, and where they were connected.
    disks: Vec<(String, String)>,
}

impl Recovery {
    pub fn new(home: &str, key: &RecoveryKey) -> Self {
        let disks = key.places.iter().filter_map(|backup| match &backup.place {
            PlaceConfig::Folder(folder) => Some((backup.name.clone(), folder.path.display().to_string())),
            _ => None,
        });
        Self {
            home: home.into(),
            key: key.key.expose().into(),
            services: key.places.iter().filter_map(|backup| sign_in(&backup.place)).collect(),
            disks: disks.collect(),
        }
    }

    /// The services that somebody has to sign in to.
    pub fn services(&self) -> impl Iterator<Item = &str> {
        self.services.iter().map(|(name, _)| name.as_str())
    }

    /// For the printer. `website` is where to get the app, and `today` when this is printed.
    pub fn sheet(&self, website: &str, today: &str) -> Sheet {
        let about = format!(
            "You need this key to restore the backup of {} if the hub breaks or gets lost. Without the key, nobody can open it. Keep \
             this page somewhere safe: anyone who has it and a backup can read everything in it.",
            self.home
        );
        let website = website.trim_start_matches("https://").trim_end_matches('/');
        let install = format!("Install Private Home Hub on a computer. You can get it at {website}.");
        let place = match (self.disks.is_empty(), self.services.is_empty()) {
            (false, false) => {
                "Connect the disk with the backup to the new hub's computer. If you don't have it anymore, select \
                 Cloud service and enter the details below."
            }
            (true, false) => "Select Cloud service and enter the details below.",
            _ => "Connect the disk with the backup to the new hub's computer and select it.",
        };
        let steps = [
            install.as_str(),
            "Open it and set up a new hub, on this computer or another one.",
            "When it asks for the name of your home, select Restore from backup.",
            place,
            "Enter the recovery key. After that, everyone can sign in with the password they had.",
            "Keep the old hub turned off.",
        ];
        let mut sheet = Sheet::secret(TITLE, &about, &self.key).steps("How to restore your home", steps);
        for (name, rows) in &self.services {
            sheet = sheet.table(name, rows.iter().map(|(label, answer)| (*label, answer.as_str())));
        }
        if !self.disks.is_empty() {
            sheet = sheet.table("Backups on disks", self.disks.iter().map(|(name, at)| (name.as_str(), at.as_str())));
        }
        let again = "Print it again after you add a cloud backup or change its password.";
        sheet.note(&format!("Printed on {today}. {again}"))
    }

    /// For a password manager. Where the key is all it takes, that is all there is.
    pub fn text(&self) -> String {
        if self.services.is_empty() {
            return self.key.clone();
        }
        let mut text = format!("{TITLE}, {}\n{}\n", self.home, self.key);
        for (name, rows) in &self.services {
            let _ = write!(text, "\n{name}\n");
            for (label, answer) in rows {
                let _ = writeln!(text, "{label}: {answer}");
            }
        }
        text
    }
}

/// What the page says about the key. `saved` is the day on which the owner has shown that they have a copy.
pub fn about(overview: &BackupOverview, is_owner: bool, saved: Option<&str>) -> String {
    if !is_owner {
        return "This key is needed to restore a backup if the hub breaks. It opens everyone's private data too, so only \
                the hub's owner can see it."
            .into();
    }
    let need = "You need this key to restore a backup if the hub breaks. Without it, nobody can open your backups.";
    let lacks = overview.key_copy.as_ref().map_or(&[][..], |copy| &copy.lacks);
    match saved {
        Some(_) if !lacks.is_empty() => {
            format!("{need} Your copy doesn't have the sign-in details for {}.", listed(lacks))
        }
        Some(day) => format!("{need} You saved a copy on {day}."),
        None => need.into(),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::{Folder, NewBackup, Secret, WebDav};

    use super::*;

    #[test]
    fn the_sheet_has_everything_but_the_disk() {
        let disk =
            NewBackup { name: "Blue disk".into(), place: PlaceConfig::Folder(Folder { path: "/media/blue".into() }) };
        let dav = WebDav {
            url: "https://u123456.your-storagebox.de".into(),
            username: "u123456".into(),
            password: Secret::new("l1O0"),
            prefix: "private-home-hub".into(),
        };
        let cloud = NewBackup { name: "Hetzner Storage Box".into(), place: PlaceConfig::WebDav(dav) };
        let key = RecoveryKey { key: Secret::new("ABCD-EFGH"), places: vec![disk.clone(), cloud] };
        let both = Recovery::new("Our home", &key);
        let page = both.sheet("https://github.com/someone/hub/", "27 December 2026").page();
        for part in ["ABCD", "l1O0", "/media/blue", "at github.com/someone/hub.", "Printed on 27 December 2026."] {
            assert!(page.contains(part), "{part} is missing: {page}");
        }
        assert!(both.text().ends_with("ABCD-EFGH\n\nHetzner Storage Box\nUsername: u123456\nPassword: l1O0\n"));
        // It can be pasted where the app asks for it.
        assert_eq!(Recovery::new("Our home", &RecoveryKey { places: vec![disk], ..key }).text(), "ABCD-EFGH");
    }
}
