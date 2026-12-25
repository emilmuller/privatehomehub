//! Warns whoever runs the hub before its disk is full. Nothing new could be saved then, no photo and no message, and a
//! database that finds no room stops altogether.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_backup::{Backups, Space, space};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::notices::{Notice, Thing, ThingKind, Weight};
use hub_vault::Vault;
use tokio::sync::Mutex;

const GB: u64 = 1_000_000_000;
/// The databases need this much to go on working, and an update as well.
const ALMOST_NOTHING: u64 = 2 * GB;
/// A large disk with this much left is no reason to do anything yet.
const PLENTY: u64 = 20 * GB;
/// Everybody's apps ask again and again, and a disk does not fill up in a moment.
const STILL_TRUE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub struct DiskSpace {
    vault: Vault,
    backups: Backups,
    measured: Arc<Mutex<Option<(Instant, Vec<Space>)>>>,
}

impl DiskSpace {
    pub fn new(vault: Vault, backups: Backups) -> Self {
        Self { vault, backups, measured: Arc::default() }
    }

    /// The disks of the hub, the one with the hub itself first.
    async fn disks(&self) -> anyhow::Result<Vec<Space>> {
        let mut measured = self.measured.lock().await;
        if let Some((_, disks)) = measured.as_ref().filter(|(at, _)| at.elapsed() < STILL_TRUE) {
            return Ok(disks.clone());
        }
        let folders = self.backups.folders();
        let disks = tokio::task::spawn_blocking(move || measure(folders)).await??;
        *measured = Some((Instant::now(), disks.clone()));
        Ok(disks)
    }
}

fn measure(folders: Vec<PathBuf>) -> anyhow::Result<Vec<Space>> {
    let mut disks: Vec<Space> = Vec::new();
    for folder in folders {
        // A disk that is not connected is another matter, which the page with the storage shows.
        let Some(disk) = space(&folder)? else { continue };
        if disks.iter().all(|other| other.place != disk.place) {
            disks.push(disk);
        }
    }
    Ok(disks)
}

fn weight(disk: &Space) -> Option<Weight> {
    let little = (disk.whole / 20).clamp(ALMOST_NOTHING, PLENTY);
    match disk.free {
        free if free < ALMOST_NOTHING => Some(Weight::Urgent),
        free if free < little => Some(Weight::Matters),
        _ => None,
    }
}

fn notice(disk: &Space, is_the_hubs: bool, asked: &Asked) -> Option<Notice> {
    let weight = weight(disk)?;
    let (which, whose) = if is_the_hubs { ("hub", "The hub's disk") } else { ("files", "The disk with your files") };
    let (stage, title) = match weight {
        Weight::Urgent => ("full", format!("{whose} is almost full")),
        _ => ("low", format!("{whose} is running low on space")),
    };
    let amount = |bytes: u64| match bytes as f64 / GB as f64 {
        few @ ..10. => format!("{few:.1} GB"),
        many => format!("{many:.0} GB"),
    };
    let today = asked.today();
    let left = format!("{} of {} left.", amount(disk.free), amount(disk.whole));
    Some(Notice {
        // Somebody who waved it off hears of it again when it gets worse, or when nothing has changed in a month.
        id: format!("{which}-{stage}@{}-{}", today.year(), today.month()),
        kind: "disk".into(),
        icon: "💾".into(),
        title,
        text: format!(
            "{left} When it's full, nothing new can be saved. Delete what you don't need, or move your files to another \
             disk."
        ),
        weight,
        at: None,
        people: vec![],
        private: false,
        about: Some(Thing::new(ThingKind::Backups, "")),
        opens: None,
        presses: vec![],
    })
}

impl Lookout for DiskSpace {
    fn id(&self) -> &'static str {
        "space"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let in_charge = self.vault.in_charge().await.map_err(|error| error.to_string())?;
            // The others can do nothing about it.
            if in_charge.iter().all(|(user, _)| *user != asked.user) {
                return Ok(vec![]);
            }
            let disks = self.disks().await.map_err(|error| error.to_string())?;
            let notices = disks.iter().enumerate().filter_map(|(index, disk)| notice(disk, index == 0, asked));
            Ok(notices.collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use uuid::Uuid;

    use super::*;

    fn disk(free: u64, whole: u64) -> Space {
        Space { place: "/".into(), free, whole }
    }

    #[test]
    fn how_little_is_too_little_depends_on_the_disk() {
        let at = |free, whole| weight(&disk(free * GB, whole * GB));
        // A small computer with a memory card, a laptop, and a large disk.
        assert_eq!([at(3, 32), at(1, 32)], [None, Some(Weight::Urgent)]);
        assert_eq!([at(30, 500), at(19, 500), at(1, 500)], [None, Some(Weight::Matters), Some(Weight::Urgent)]);
        assert_eq!([at(25, 8000), at(19, 8000)], [None, Some(Weight::Matters)]);
    }

    #[test]
    fn it_says_how_much_is_left_and_comes_back_when_it_gets_worse() {
        let now = "2026-12-24T12:00:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true };
        let low = notice(&disk(12_300_000_000, 500 * GB), true, &asked).unwrap();
        assert_eq!(low.title, "The hub's disk is running low on space");
        assert!(low.text.starts_with("12 GB of 500 GB left."));
        let full = notice(&disk(1_440_000_000, 500 * GB), false, &asked).unwrap();
        assert_eq!(full.title, "The disk with your files is almost full");
        assert!(full.text.starts_with("1.4 GB of 500 GB left."));
        assert_ne!(low.id, full.id);
    }
}
