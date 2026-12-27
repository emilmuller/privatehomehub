//! Where copies of everything are kept: whether all is safe, what each place has, and what it costs.

pub mod recovery;
pub mod services;

use hub_protocol::{Backup, BackupOverview, Disk, Offer};
use hub_words::{Region, capital, count, listed, many, money, size};
use jiff::ZonedDateTime;

/// What the picture beside the first line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Trouble,
    Restoring,
    Copying,
    Shield,
    /// It is about the recovery key.
    Key,
}

/// The first thing to know: is everything safe?
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub sign: Sign,
    /// There is nothing that somebody has to do.
    pub is_good: bool,
    pub title: &'static str,
    pub text: String,
}

impl Verdict {
    /// The owner reads something else than the other administrators, who can't see the recovery key.
    pub fn of(overview: &BackupOverview, is_owner: bool) -> Self {
        let is = |sign, is_good, title, text: &str| Self { sign, is_good, title, text: text.into() };
        let has = |on_a_disk: bool| {
            overview.backups.iter().any(|it| it.on_a_disk == on_a_disk && is_good(it) && !it.beside_the_hub)
        };
        let home = &overview.home;
        if let Some(problem) = &home.problem {
            let (title, text) = match home.moving {
                Some(_) => ("Moving your files is paused", "The hub retries every minute."),
                None => ("Can't access your files", "They'll be available when it's connected again."),
            };
            return is(Sign::Trouble, false, title, &format!("{}. {text}", capital(problem)));
        }
        if let Some(returning) = &overview.returning {
            let (done, total) = (count(returning.done), files(returning.total));
            let text = format!("{done} of {total} restored. You can keep using the hub.");
            return is(Sign::Restoring, true, "Restoring your files", &text);
        }
        if overview.lost > 0 {
            let text = match overview.backups.iter().any(|it| it.frozen) {
                true => "A backup may have them.",
                false => "No connected backup has them. If you have another disk with a backup, connect it.",
            };
            let text = format!("{}. {text}", files(overview.lost));
            return is(Sign::Trouble, false, "Some files are damaged or missing", &text);
        }
        if overview.backups.iter().any(|it| it.state.problem.is_some()) {
            let text = "Your files are fine, but a backup isn't up to date. See below.";
            return is(Sign::Trouble, false, "A backup needs attention", text);
        }
        if let Some(copy) = overview.key_copy.as_ref().filter(|_| !overview.backups.is_empty()) {
            let whose = if is_owner { "Save it below." } else { "Ask the hub's owner to save it." };
            if copy.saved_at.is_none() {
                let text = format!("Without it, nobody can open your backups if the hub breaks. {whose}");
                return is(Sign::Key, false, "Recovery key not saved", &text);
            }
            if !copy.lacks.is_empty() {
                let again = if is_owner { "Save it again below." } else { "Ask the hub's owner to save it again." };
                let text =
                    format!("The saved copy doesn't have the sign-in details for {}. {again}", listed(&copy.lacks));
                return is(Sign::Key, false, "Recovery key out of date", &text);
            }
        }
        match (has(true), has(false)) {
            (true, true) => {
                let text = "Your data is on the hub, on another disk and in the cloud.";
                is(Sign::Shield, true, "Fully backed up", text)
            }
            (true, false) => {
                let text = "Add a cloud backup to protect against fire and theft.";
                is(Sign::Shield, true, "Backed up to a disk", text)
            }
            (false, true) => {
                let text = "Add a backup on another disk to restore files faster.";
                is(Sign::Shield, true, "Backed up to the cloud", text)
            }
            _ if overview.backups.iter().any(|it| it.beside_the_hub && is_good(it)) => {
                let text = "It won't help if the disk fails. Use a separate disk.";
                is(Sign::Shield, false, "The backup is on the same disk", text)
            }
            _ if !overview.backups.is_empty() => {
                let text = "This can take a while. You can keep using the hub.";
                is(Sign::Copying, true, "Creating the first backup", text)
            }
            _ if !home.on_a_disk => {
                let text = "Your files are in the cloud, but names, albums, chats and calendars are only on the hub. A \
                            backup includes them.";
                is(Sign::Shield, false, "Partly backed up", text)
            }
            _ => {
                let text = "If the hub breaks or gets stolen, you lose everything on it. Setting up a backup takes two \
                            minutes.";
                is(Sign::Shield, false, "No backup", text)
            }
        }
    }
}

/// One of the three places where files can be.
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    /// There is a good copy.
    pub is_lit: bool,
    pub title: String,
    pub text: String,
    /// How much of something has arrived, from 0 to 1.
    pub progress: Option<f32>,
    /// Nothing has been chosen for it yet.
    pub is_empty: bool,
}

impl Station {
    /// Where the files themselves are.
    pub fn home(overview: &BackupOverview) -> Self {
        let place = &overview.home;
        Self {
            is_lit: place.problem.is_none(),
            title: if place.own { "On the hub".into() } else { place.name.clone() },
            text: match &place.moving {
                Some(moving) => format!("Moving from {}", moving.from),
                None => format!("{}, {}", files(overview.files), size(overview.bytes as i64)),
            },
            // Until it knows how much there is, nothing has arrived.
            progress: place.moving.as_ref().map(|it| it.done as f32 / it.total.max(1) as f32),
            is_empty: false,
        }
    }

    pub fn disk(overview: &BackupOverview) -> Self {
        let disks = overview.backups.iter().filter(|it| it.on_a_disk && !it.beside_the_hub);
        Self::of("Another disk", disks.collect(), || "A USB disk or a second internal disk.".into())
    }

    /// `offers` say what the cheapest one would cost.
    pub fn cloud(overview: &BackupOverview, offers: &[Offer]) -> Self {
        let clouds = overview.backups.iter().filter(|it| !it.on_a_disk);
        Self::of("Cloud", clouds.collect(), || {
            let why = "Protects against fire and theft.";
            match offers.iter().find(|offer| offer.id != "home") {
                Some(cheapest) if cheapest.per_month == 0.0 => format!("{why} Free for your current files."),
                Some(cheapest) => {
                    let price = capital(&money(cheapest.per_month, &cheapest.currency));
                    format!("{why} {price} a month for your current files.")
                }
                None => why.into(),
            }
        })
    }

    fn of(title: &str, backups: Vec<&Backup>, none: impl FnOnce() -> String) -> Self {
        let text = match backups.as_slice() {
            [] => none(),
            [one] => one.name.clone(),
            more => format!("{} backups", more.len()),
        };
        let (is_lit, is_empty) = (backups.iter().any(|it| is_good(it)), backups.is_empty());
        Self { is_lit, title: title.into(), text, progress: None, is_empty }
    }
}

fn is_good(backup: &Backup) -> bool {
    backup.state.succeeded_at.is_some() && backup.state.problem.is_none()
}

/// How far a backup is, and what is in the way.
pub fn state(backup: &Backup, now: &ZonedDateTime, region: &Region) -> String {
    let state = &backup.state;
    if let Some(from) = state.waits_until {
        let from = region.until(from, now);
        return format!(
            "The next backup is on {from}, in case the old hub is still on. If you've turned it off, select Back up now"
        );
    }
    let copied = format!("{} backed up", files(state.files));
    // Restoring brings back everything as it was then.
    let last = state.databases_at.map(|then| format!("Last backup {}", region.ago(then, now)));
    match (&state.problem, last) {
        (Some(problem), Some(last)) if state.waiting > 0 => {
            let are = if state.waiting == 1 { "isn't" } else { "aren't" };
            format!("{} {are} backed up. {problem}. {last}", files(state.waiting))
        }
        (Some(problem), Some(last)) => format!("{problem}. {last}"),
        (Some(problem), None) => problem.clone(),
        (None, Some(last)) if state.waiting > 0 => format!("{copied}, {} pending. {last}", count(state.waiting)),
        (None, Some(last)) => format!("{copied}. {last}"),
        (None, None) => format!("{copied} so far"),
    }
}

/// What a place costs in a month.
pub fn price(offer: &Offer) -> String {
    if offer.per_month == 0.0 { "free".into() } else { money(offer.per_month, &offer.currency) }
}

pub fn price_of_restoring(offer: &Offer) -> String {
    match offer.full_restore {
        0.0 => "Free to restore.".into(),
        amount => format!("{} for a full restore.", money(amount, &offer.currency)),
    }
}

/// How much room is on a disk, and what to know before choosing it.
pub fn about_disk(disk: &Disk) -> String {
    let bytes = size(disk.bytes as i64);
    let room = match disk.free {
        Some(free) => format!("{} free of {bytes}", size(free as i64)),
        None => format!("{bytes}. In use on the hub's computer. Choosing it makes it unavailable there"),
    };
    let helps = if disk.holds_the_hub { ". The hub is on this disk, so this won't help if it fails." } else { "" };
    room + helps
}

/// What a provider gets to know.
const PROVIDER: &str = "Sees the number, size and date of the encrypted files, and nothing else";

/// What backups are and what is done with them, by what each line is about.
pub fn about_backups(overview: &BackupOverview) -> Vec<(&'static str, &'static str)> {
    let mut lines = vec![
        ("Schedule", "Every 6 hours, and within an hour after files are added or deleted"),
        ("Includes", "Files, photos, chats, calendars, emails and accounts of everyone at home"),
        ("Encryption", "Encrypted on the hub before anything is copied. Only the recovery key opens a backup"),
        ("Checks", "Every file is read once a month. Damaged files are repaired from another copy"),
    ];
    // A disk at home belongs to nobody else.
    lines.extend(overview.backups.iter().any(|it| !it.on_a_disk).then_some(("Provider", PROVIDER)));
    lines
}

/// What happens to every file, wherever it is.
pub fn about_storage(overview: &BackupOverview) -> Vec<(&'static str, String)> {
    let home = &overview.home;
    let mut lines = vec![
        ("Location", home.place.clone()),
        ("Encryption", "Every file is encrypted with its own key before it's stored, on the hub too".into()),
        ("Checks", "Every file is read once a month. Damaged files are repaired from a backup".into()),
        ("Trash", "Deleted files are kept for 30 days".into()),
    ];
    lines.extend((!home.on_a_disk).then(|| ("Provider", PROVIDER.into())));
    lines
}

fn files(number: u64) -> String {
    many(number as usize, "file", "files")
}

#[cfg(test)]
mod tests {
    use hub_protocol::{BackupState, FilesHome, KeyCopy};
    use jiff::{Timestamp, ToSpan, tz::TimeZone};
    use uuid::Uuid;

    use super::*;

    const NOW: Timestamp = Timestamp::constant(1_790_000_000, 0);

    fn backup(on_a_disk: bool, state: BackupState) -> Backup {
        Backup {
            id: Uuid::nil(),
            name: "Blue disk".into(),
            place: "/media/blue".into(),
            frozen: false,
            on_a_disk,
            beside_the_hub: false,
            state,
        }
    }

    fn done() -> BackupState {
        BackupState { succeeded_at: Some(NOW), databases_at: Some(NOW), files: 12, ..Default::default() }
    }

    fn overview(backups: Vec<Backup>) -> BackupOverview {
        let home = FilesHome {
            name: "Hub".into(),
            place: "/var/hub".into(),
            own: true,
            on_a_disk: true,
            moving: None,
            problem: None,
        };
        let key_copy = Some(KeyCopy { saved_at: Some(NOW), lacks: vec![] });
        BackupOverview {
            home,
            running: false,
            files: 12,
            bytes: 48_000_000,
            lost: 0,
            returning: None,
            backups,
            key_copy,
        }
    }

    #[test]
    fn the_first_line_says_whether_all_is_safe() {
        let title = |backups| Verdict::of(&overview(backups), true).title;
        assert_eq!(title(vec![]), "No backup");
        assert_eq!(title(vec![backup(true, BackupState::default())]), "Creating the first backup");
        assert_eq!(title(vec![backup(true, done())]), "Backed up to a disk");
        assert_eq!(title(vec![backup(true, done()), backup(false, done())]), "Fully backed up");
        let beside = Backup { beside_the_hub: true, ..backup(true, done()) };
        assert_eq!(title(vec![beside]), "The backup is on the same disk");
        // A problem comes before everything that is well.
        let broken = BackupState { problem: Some("The disk is full".into()), ..done() };
        let verdict = Verdict::of(&overview(vec![backup(true, broken), backup(false, done())]), true);
        assert_eq!((verdict.title, verdict.is_good), ("A backup needs attention", false));
        let lost = BackupOverview { lost: 2, ..overview(vec![backup(true, done())]) };
        assert!(Verdict::of(&lost, true).text.starts_with("2 files. "));
    }

    #[test]
    fn no_backup_is_good_without_the_key_to_it() {
        let all = |saved_at, lacks: &[&str]| {
            let key_copy = Some(KeyCopy { saved_at, lacks: lacks.iter().map(|it| (*it).to_owned()).collect() });
            BackupOverview { key_copy, ..overview(vec![backup(true, done()), backup(false, done())]) }
        };
        let unsaved = Verdict::of(&all(None, &["Wasabi"]), true);
        assert_eq!((unsaved.sign, unsaved.is_good, unsaved.title), (Sign::Key, false, "Recovery key not saved"));
        assert!(Verdict::of(&all(None, &[]), false).text.ends_with("Ask the hub's owner to save it."));
        let old = Verdict::of(&all(Some(NOW), &["Wasabi"]), true);
        assert_eq!(old.text, "The saved copy doesn't have the sign-in details for Wasabi. Save it again below.");
        assert_eq!(Verdict::of(&all(Some(NOW), &[]), true).title, "Fully backed up");
        // There is nothing to open yet, and an older hub doesn't say.
        let none = BackupOverview { backups: vec![], ..all(None, &[]) };
        assert_eq!(Verdict::of(&none, true).title, "No backup");
        let older = BackupOverview { key_copy: None, ..all(None, &[]) };
        assert_eq!(Verdict::of(&older, true).title, "Fully backed up");
    }

    #[test]
    fn every_backup_says_how_far_it_is() {
        let now = NOW.checked_add(5.minutes()).unwrap().to_zoned_datetime(TimeZone::UTC);
        let state = |state| super::state(&backup(true, state), &now, &Region::from_locale("nb-NO"));
        assert_eq!(state(done()), "12 files backed up. Last backup 5 minutes ago");
        assert_eq!(
            state(BackupState { waiting: 3, ..done() }),
            "12 files backed up, 3 pending. Last backup 5 minutes ago"
        );
        assert_eq!(state(BackupState { files: 1, ..Default::default() }), "1 file backed up so far");
        let broken = BackupState { problem: Some("The disk is full".into()), waiting: 1, ..done() };
        assert_eq!(state(broken), "1 file isn't backed up. The disk is full. Last backup 5 minutes ago");
    }

    #[test]
    fn a_place_without_a_backup_offers_one() {
        let overview = overview(vec![backup(true, done())]);
        let (disk, cloud) = (Station::disk(&overview), Station::cloud(&overview, &[]));
        assert_eq!((disk.is_lit, disk.text.as_str()), (true, "Blue disk"));
        assert_eq!((cloud.is_empty, cloud.text.as_str()), (true, "Protects against fire and theft."));
        assert_eq!(Station::home(&overview).text, "12 files, 48 MB");
    }
}
