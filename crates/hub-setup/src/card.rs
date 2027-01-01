//! Memory cards that a small computer starts from, see `image` in the repository. The app finds one that is in this
//! computer and puts the secret onto it by which it recognizes the new hub, see [`hub_protocol::prepared`].

use std::{fs, io, path::Path};

use hub_protocol::prepared::{CARD, Card, INSTALLED, OWN_STORAGE, SECRET};
use sysinfo::{DiskRefreshKind, Disks};

/// How a card is that was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardIs {
    /// Everything is on it that the first start should know.
    Ready,
    /// It has a hub on it already, which has started at least once.
    Used,
}

/// Prepares the card that is in this computer. `None` if there is none. The hub runs from the card, or with `own_storage`
/// from the storage of the computer, where everything else gets deleted.
pub fn prepare_card(secret: &str, own_storage: bool) -> io::Result<Option<CardIs>> {
    let all = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing());
    let all = all.map_err(io::Error::other)?;
    all.iter().find_map(|disk| prepare(disk.mount_point(), secret, own_storage).transpose()).transpose()
}

/// Does that if this is where a card shows its files.
fn prepare(place: &Path, secret: &str, own_storage: bool) -> io::Result<Option<CardIs>> {
    let Ok(card) = fs::read(place.join(CARD)) else { return Ok(None) };
    if serde_json::from_slice::<Card>(&card).is_err() {
        return Ok(None);
    }
    if place.join(INSTALLED).exists() {
        return Ok(Some(CardIs::Used));
    }
    let own = place.join(OWN_STORAGE);
    let is_right = own.exists() == own_storage;
    match own_storage {
        _ if is_right => {}
        true => drop(fs::File::create(&own)?),
        false => fs::remove_file(&own)?,
    }
    let file = place.join(SECRET);
    if is_right && fs::read_to_string(&file).is_ok_and(|there| there == secret) {
        return Ok(Some(CardIs::Ready));
    }
    // People take the card out as soon as the app says that it is ready, so all of it has to be on the card by then.
    let mut file = fs::File::create(file)?;
    io::Write::write_all(&mut file, secret.as_bytes())?;
    file.sync_all()?;
    Ok(Some(CardIs::Ready))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_gets_the_secret_until_there_is_a_hub_on_it() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path();
        assert_eq!(prepare(place, "one", false).unwrap(), None);
        fs::write(place.join(CARD), br#"{"board": "green", "later": 1}"#).unwrap();
        assert_eq!(prepare(place, "one", false).unwrap(), Some(CardIs::Ready));
        assert!(!place.join(OWN_STORAGE).exists());
        assert_eq!(fs::read_to_string(place.join(SECRET)).unwrap(), "one");
        // Another computer prepared it, or this one before it was set up again.
        assert_eq!(prepare(place, "two", true).unwrap(), Some(CardIs::Ready));
        assert!(place.join(OWN_STORAGE).exists());
        assert_eq!(fs::read_to_string(place.join(SECRET)).unwrap(), "two");
        assert_eq!(prepare(place, "two", false).unwrap(), Some(CardIs::Ready));
        assert!(!place.join(OWN_STORAGE).exists());
        fs::write(place.join(INSTALLED), "").unwrap();
        assert_eq!(prepare(place, "three", true).unwrap(), Some(CardIs::Used));
        assert_eq!(fs::read_to_string(place.join(SECRET)).unwrap(), "two");
    }
}
