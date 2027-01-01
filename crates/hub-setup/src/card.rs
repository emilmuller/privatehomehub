//! Memory cards and USB sticks that a small computer starts from, see `image` in the repository. The app finds one that is
//! in this computer and puts the secret onto it by which it recognizes the new hub, see [`hub_protocol::prepared`].

use std::{fs, io, path::Path};

use hub_protocol::prepared::{CARD, Card, INSTALLED, LETS_IN, OWN_STORAGE, SECRET};
use sysinfo::{DiskRefreshKind, Disks};

use crate::home_assistant;

/// How a card is that was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardIs {
    /// Everything is on it that the first start should know.
    Ready,
    /// It has a hub on it already, which has started at least once.
    Used,
}

/// What somebody wants to do with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardFor {
    /// The hub runs from the card, and what is on the computer stays.
    #[default]
    Hub,
    /// The card installs the hub on the storage of the computer, where everything else gets deleted.
    Installing,
    /// A stick does that, and the system that is there has to start from it, see
    /// [`start_from_stick`](crate::start_from_stick).
    InstallingFromStick,
}

/// Prepares the card that is in this computer. `None` if there is none.
pub fn prepare_card(secret: &str, purpose: CardFor) -> io::Result<Option<CardIs>> {
    let all = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing());
    let all = all.map_err(io::Error::other)?;
    all.iter().find_map(|disk| prepare(disk.mount_point(), secret, purpose).transpose()).transpose()
}

/// Does that if this is where a card shows its files.
fn prepare(place: &Path, secret: &str, purpose: CardFor) -> io::Result<Option<CardIs>> {
    let Ok(card) = fs::read(place.join(CARD)) else { return Ok(None) };
    if serde_json::from_slice::<Card>(&card).is_err() {
        return Ok(None);
    }
    if place.join(INSTALLED).exists() {
        return Ok(Some(CardIs::Used));
    }
    let moves = (purpose != CardFor::Hub).then(String::new);
    let lets_in = (purpose == CardFor::InstallingFromStick).then(|| {
        // Whoever develops the hub may have added their own key.
        let (ours, there) =
            (home_assistant::lets_in(secret), fs::read_to_string(place.join(LETS_IN)).unwrap_or_default());
        if there.contains(&ours) { there } else { there + &ours }
    });
    for (name, words) in [(OWN_STORAGE, moves), (LETS_IN, lets_in), (SECRET, Some(secret.to_owned()))] {
        write(&place.join(name), words)?;
    }
    Ok(Some(CardIs::Ready))
}

/// Makes a file what it should be, or takes it away. This happens again and again while the card is there, so it only
/// writes if something is different.
fn write(file: &Path, words: Option<String>) -> io::Result<()> {
    match words {
        Some(words) if fs::read_to_string(file).is_ok_and(|there| there == words) => Ok(()),
        // People take the card out as soon as the app says that it is ready, so all of it has to be on the card by then.
        Some(words) => {
            let mut file = fs::File::create(file)?;
            io::Write::write_all(&mut file, words.as_bytes())?;
            file.sync_all()
        }
        None if file.exists() => fs::remove_file(file),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_gets_what_it_is_for_until_there_is_a_hub_on_it() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path();
        let has = |name: &str| place.join(name).exists();
        let secret = || fs::read_to_string(place.join(SECRET)).unwrap();
        assert_eq!(prepare(place, "one", CardFor::Hub).unwrap(), None);
        assert!(!has(SECRET));
        fs::write(place.join(CARD), br#"{"board": "green", "later": 1}"#).unwrap();
        assert_eq!(prepare(place, "one", CardFor::Hub).unwrap(), Some(CardIs::Ready));
        assert!(!has(OWN_STORAGE) && !has(LETS_IN) && secret() == "one");
        // Another computer prepared it, or this one before it was set up again.
        assert_eq!(prepare(place, "two", CardFor::InstallingFromStick).unwrap(), Some(CardIs::Ready));
        assert!(has(OWN_STORAGE) && secret() == "two");
        let lets_in = fs::read_to_string(place.join(LETS_IN)).unwrap();
        assert!(lets_in.starts_with("ssh-ed25519 ") && lets_in.ends_with('\n') && lets_in.lines().count() == 1);
        let both = format!("ssh-ed25519 AAAA somebody\n{lets_in}");
        fs::write(place.join(LETS_IN), &both).unwrap();
        assert_eq!(prepare(place, "two", CardFor::InstallingFromStick).unwrap(), Some(CardIs::Ready));
        assert_eq!(fs::read_to_string(place.join(LETS_IN)).unwrap(), both);
        assert_eq!(prepare(place, "two", CardFor::Installing).unwrap(), Some(CardIs::Ready));
        assert!(has(OWN_STORAGE) && !has(LETS_IN));
        assert_eq!(prepare(place, "two", CardFor::Hub).unwrap(), Some(CardIs::Ready));
        assert!(!has(OWN_STORAGE));
        fs::write(place.join(INSTALLED), "").unwrap();
        assert_eq!(prepare(place, "three", CardFor::Installing).unwrap(), Some(CardIs::Used));
        assert!(!has(OWN_STORAGE) && secret() == "two");
    }
}
