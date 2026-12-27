//! Tells the owner when there is no backup, or when it has not worked for days, because nobody looks at a page where all
//! was well last time.

use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Backup, KeyCopy, Role,
    notices::{Notice, Thing, ThingKind, Weight},
};
use hub_vault::Vault;
use hub_words::listed;
use jiff::{SignedDuration, fmt::strtime};

use crate::{Backups, settings::Target};

/// Nobody thinks of backups on the first evening. After that, there is something to lose.
const SETTLED: SignedDuration = SignedDuration::from_hours(3 * 24);

/// Whoever adds a backup is asked right away. This is for those who said "Later", and for backups that someone else added.
const LATER: SignedDuration = SignedDuration::from_hours(24);

/// A disk that is taken along for a weekend, or a night without internet, is nothing to talk about.
const PATIENCE: SignedDuration = SignedDuration::from_hours(3 * 24);

fn failing(backup: &Backup, asked: &Asked) -> Option<Notice> {
    let problem = backup.state.problem.as_ref()?;
    let since = backup.state.succeeded_at;
    if since.is_some_and(|since| asked.now.duration_since(since) < PATIENCE) {
        return None;
    }
    let title = match since.and_then(|since| strtime::format("%-d %B", asked.day_of(since)).ok()) {
        Some(day) => format!("The backup to {} hasn't worked since {day}", backup.name),
        None => format!("The backup to {} doesn't work", backup.name),
    };
    Some(notice(format!("failing:{}", backup.id), "failing", title, format!("{problem}.")))
}

/// After several tries, because each time the hub makes a new one.
fn unusable(target: &Target) -> Option<Notice> {
    let problem = target.state.tested.as_ref()?.problem.as_ref()?;
    let title = format!("The backup to {} can't be restored", target.name);
    let text = format!("{problem}. New backups don't work either. Back up to another disk or a cloud service.");
    (target.failed_tests >= 3).then(|| notice(format!("unusable:{}", target.id), "unusable", title, text))
}

fn missing() -> Notice {
    let text = "If the hub breaks, everything on it is lost. Back it up to another disk or a cloud service.";
    notice("none".into(), "none", "There is no backup of your home".into(), text.into())
}

/// Without the recovery key, all backups are worth nothing.
fn unsaved(copy: &KeyCopy) -> Notice {
    let (title, text) = match copy.saved_at {
        None => (
            "Save the recovery key for your backups",
            "If the hub breaks, nobody can open the backups without it. Print it or save it in a password manager."
                .to_owned(),
        ),
        Some(_) => (
            "Your copy of the recovery key is out of date",
            format!("It doesn't have the sign-in details for {}. Print it or save it again.", listed(&copy.lacks)),
        ),
    };
    notice("recovery-key".into(), "recovery-key", title.into(), text)
}

fn lost(files: u64) -> Notice {
    let title = match files {
        1 => "A file on the hub is damaged or missing".into(),
        _ => format!("{files} files on the hub are damaged or missing"),
    };
    notice(
        "lost".into(),
        "lost",
        title,
        "No connected backup has them. If you have another disk with a backup, connect it.".into(),
    )
}

fn notice(id: String, kind: &str, title: String, text: String) -> Notice {
    Notice {
        id,
        kind: kind.into(),
        icon: "💾".into(),
        title,
        text,
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: Some(Thing::new(ThingKind::Backups, "")),
        presses: vec![],
    }
}

/// Keeps an eye on the backups for whoever is in charge of the hub.
pub struct Watch {
    pub backups: Backups,
    pub vault: Vault,
}

impl Watch {
    async fn found(&self, asked: &Asked) -> anyhow::Result<Vec<Notice>> {
        // Nobody else can do anything about it.
        if !self.vault.in_charge().await?.iter().any(|(user, _)| *user == asked.user) {
            return Ok(vec![]);
        }
        let overview = self.backups.overview().await?;
        let mut found: Vec<Notice> = overview.backups.iter().filter_map(|backup| failing(backup, asked)).collect();
        if overview.backups.is_empty() && asked.now.duration_since(self.backups.0.era.since) > SETTLED {
            found.push(missing());
        }
        if overview.lost > 0 && overview.returning.is_none() {
            found.push(lost(overview.lost));
        }
        let (copy, since) = {
            let settings = self.backups.settings();
            found.extend(settings.targets.iter().filter_map(unusable));
            (settings.key_copy(), settings.unsaved_since())
        };
        // Only the owner may see the key.
        if since.is_some_and(|since| asked.now.duration_since(since) > LATER)
            && self.vault.account_of(asked.person).await?.is_some_and(|account| account.role == Role::Owner)
        {
            found.push(unsaved(&copy));
        }
        Ok(found)
    }
}

impl Lookout for Watch {
    fn id(&self) -> &'static str {
        "backup"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.found(asked).await.map_err(|error| error.to_string()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_protocol::BackupState;
    use jiff::{Timestamp, tz::TimeZone};
    use uuid::Uuid;

    #[test]
    fn only_a_backup_that_fails_for_days_is_worth_a_word() {
        let now: Timestamp = "2027-03-10T12:00:00Z".parse().unwrap();
        let (user, person) = (Uuid::nil(), Uuid::nil());
        let asked = Asked { user, person, now, zone: TimeZone::UTC, clock_24: true };
        let backup = |succeeded_at: Option<&str>, problem: Option<&str>| Backup {
            id: Uuid::nil(),
            name: "Blue disk".into(),
            place: String::new(),
            frozen: false,
            on_a_disk: true,
            beside_the_hub: false,
            state: BackupState {
                succeeded_at: succeeded_at.map(|at| at.parse().unwrap()),
                problem: problem.map(Into::into),
                ..BackupState::default()
            },
        };
        let away = Some("The disk isn't connected");
        assert_eq!(failing(&backup(Some("2027-03-01T12:00:00Z"), None), &asked), None);
        assert_eq!(failing(&backup(Some("2027-03-08T12:00:00Z"), away), &asked), None);
        let found = failing(&backup(Some("2027-03-01T12:00:00Z"), away), &asked).unwrap();
        assert_eq!(found.title, "The backup to Blue disk hasn't worked since 1 March");
        assert_eq!(found.text, "The disk isn't connected.");
        assert_eq!(failing(&backup(None, away), &asked).unwrap().title, "The backup to Blue disk doesn't work");
    }
}
