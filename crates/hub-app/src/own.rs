//! What the app keeps on this computer for each person. All of it is in one folder for each account, so that nothing
//! stays behind when an account is removed. Other people may use the same computer: whatever is private in there has to
//! be sealed with [`hub_client::Session::locker`].

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::App;
use uuid::Uuid;

use crate::{Account, folder};

/// Whoever left a moment ago may still be closing a file.
const TRIES: usize = 5;

/// The same for any account, for what is needed before somebody signs in.
pub fn folder_of(account: Uuid) -> Option<PathBuf> {
    Some(folder()?.join("accounts").join(account.to_string()))
}

/// Where a feature keeps what belongs to whoever is signed in.
pub fn own_folder(cx: &App) -> Option<PathBuf> {
    folder_of(cx.global::<Account>().me.user_id)
}

/// Where this computer keeps what the hub answered somebody, for when the hub cannot be reached.
pub fn copies_of(account: Uuid) -> Option<PathBuf> {
    Some(folder_of(account)?.join("copies"))
}

/// Removes everything of an account from this computer. Nobody may be signed in with it.
pub fn forget_account(account: Uuid, cx: &mut App) {
    crate::windows::forget_account(account, cx);
    let Some(folder) = folder_of(account) else { return };
    let executor = cx.background_executor().clone();
    let remove = async move {
        for _ in 0..TRIES {
            match fs::remove_dir_all(&folder) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    tracing::warn!(%error, "something of a removed account is still on this computer");
                }
                _ => return,
            }
            executor.timer(Duration::from_secs(1)).await;
        }
    };
    cx.background_executor().spawn(remove).detach();
}

/// Makes the folder for somebody who signs in.
pub(crate) fn make(account: Uuid) {
    let (Some(from), Some(to)) = (folder(), folder_of(account)) else { return };
    if let Err(error) = fs::create_dir_all(&to).and_then(|()| move_in(account, &from, &to)) {
        tracing::warn!(%error, "the folder of this account is not complete");
    }
}

/// Until 25 December 2026, every feature had a place of its own. Without the keys in `chats`, a device could not read
/// its chats any more.
fn move_in(account: Uuid, from: &Path, to: &Path) -> io::Result<()> {
    let before = [
        (format!("chats/{account}"), "chats"),
        (format!("changes-by-the-ai-{account}.redb"), "changes-by-the-ai.redb"),
        (format!("calendars-{account}.json"), "calendars.json"),
        (format!("files-{account}.json"), "files.json"),
    ];
    for (old, new) in before {
        let (old, new) = (from.join(old), to.join(new));
        if old.exists() && !new.exists() {
            fs::rename(old, new)?;
        }
    }
    // This one was for all accounts together.
    let folders = "folders-for-the-ai.json";
    if let Ok(all) = fs::read(from.join(folders))
        && !to.join(folders).exists()
    {
        let mut all: HashMap<Uuid, serde_json::Value> = serde_json::from_slice(&all)?;
        all.retain(|other, _| *other == account);
        fs::write(to.join(folders), serde_json::to_vec_pretty(&all)?)?;
    }
    // What somebody did not want to hear about was the same for everybody.
    let (quiet, chosen) = (from.join("quiet.json"), to.join("notifications.json"));
    if let Ok(off) = fs::read(quiet)
        && !chosen.exists()
    {
        let off: serde_json::Value = serde_json::from_slice(&off)?;
        fs::write(chosen, serde_json::json!({ "off": off }).to_string())?;
    }
    for gone in ["heard", &format!("browser-{account}")] {
        let _ = fs::remove_dir_all(from.join(gone));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_moves_in_with_their_own_things_only() {
        let (alice, bob) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let place = std::env::temp_dir().join(format!("own-{}", std::process::id()));
        let to = place.join("accounts").join(alice.to_string());
        fs::create_dir_all(&to).unwrap();
        fs::create_dir_all(place.join(format!("chats/{alice}"))).unwrap();
        fs::write(place.join(format!("chats/{alice}/1.letters")), "keys").unwrap();
        fs::write(place.join(format!("files-{bob}.json")), "{}").unwrap();
        let folders = serde_json::json!({ alice.to_string(): ["hers"], bob.to_string(): ["his"] });
        fs::write(place.join("folders-for-the-ai.json"), folders.to_string()).unwrap();

        // The second time, there is nothing left to do.
        move_in(alice, &place, &to).unwrap();
        move_in(alice, &place, &to).unwrap();

        assert_eq!(fs::read_to_string(to.join("chats/1.letters")).unwrap(), "keys");
        assert!(!to.join("files.json").exists());
        let folders = fs::read_to_string(to.join("folders-for-the-ai.json")).unwrap();
        assert!(folders.contains("hers") && !folders.contains("his"));
        fs::remove_dir_all(place).unwrap();
    }
}
