//! What people have begun to write. It waits for them when they close a window, look at something else, lock the app, or
//! start it again, such as for a new version.

use std::{collections::BTreeMap, fs, io, path::PathBuf, time::Duration};

use gpui_kit::{App, Context, Entity, SharedString, Task};
use hub_client::Locker;

use crate::{Account, keep, own::Own};

/// For how long somebody writes on before it is saved.
const SAVE: Duration = Duration::from_secs(1);

/// By the place that the field belongs to, such as a chat.
type Words = BTreeMap<String, String>;

/// Everything that whoever is signed in has begun to write.
struct HalfWritten {
    words: Words,
    /// Sealed, because other people may use the same computer.
    file: Option<PathBuf>,
    locker: Locker,
    /// While something is not in the file yet.
    saving: Option<Task<()>>,
}

impl HalfWritten {
    /// Nothing while nobody is signed in.
    fn of_me(cx: &mut App) -> Option<Entity<Self>> {
        Account::is_in(cx).then(|| keep(cx, Self::new))
    }

    fn new(cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|this, _| {
            this.save();
            async {}
        })
        .detach();
        let Account { session, me } = cx.global::<Account>();
        let (file, locker) = (Own::HalfWritten.of(me.user_id), session.locker("half written"));
        let words = file.as_ref().and_then(|file| fs::read(file).ok()).and_then(|sealed| open(&locker, &sealed));
        Self { words: words.unwrap_or_default(), file, locker, saving: None }
    }

    fn keep(&mut self, place: &str, text: &str, cx: &mut Context<Self>) {
        if self.words.get(place).map_or("", String::as_str) == text {
            return;
        }
        if text.trim().is_empty() {
            self.words.remove(place);
        } else {
            self.words.insert(place.into(), text.into());
        }
        self.saving.get_or_insert_with(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE).await;
                let _ = this.update(cx, |this, _| this.save());
            })
        });
    }

    fn save(&mut self) {
        if self.saving.take().is_none() {
            return;
        }
        let write = || {
            let file = self.file.as_ref().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
            fs::create_dir_all(file.parent().unwrap_or(file))?;
            // A computer that loses power halfway must not lose what was there before.
            let new = file.with_extension("new");
            fs::write(&new, seal(&self.locker, &self.words))?;
            fs::rename(new, file)
        };
        if let Err(error) = write() {
            tracing::warn!(%error, "what somebody has begun to write could not be saved");
        }
    }
}

/// Whoever leaves may still have written something in the last second.
impl Drop for HalfWritten {
    fn drop(&mut self) {
        self.save();
    }
}

/// What the file is sealed for, so that nothing else opens as one.
const PLACE: &[u8] = b"half written";

fn seal(locker: &Locker, words: &Words) -> Vec<u8> {
    locker.seal(PLACE, &serde_json::to_vec(words).expect("plain data"))
}

/// Nothing if it was sealed with another key, such as before somebody lost their password.
fn open(locker: &Locker, sealed: &[u8]) -> Option<Words> {
    serde_json::from_slice(&locker.open(PLACE, sealed).ok()?).ok()
}

/// Remembers what is in a field that belongs to `place`, such as a chat. Nothing in it means that it was sent.
pub fn keep_half_written(place: impl AsRef<str>, text: impl AsRef<str>, cx: &mut App) {
    if let Some(mine) = HalfWritten::of_me(cx) {
        mine.update(cx, |mine, cx| mine.keep(place.as_ref(), text.as_ref(), cx));
    }
}

/// What the person who is in has begun to write there.
pub fn half_written(place: impl AsRef<str>, cx: &mut App) -> Option<SharedString> {
    let mine = HalfWritten::of_me(cx)?;
    mine.read(cx).words.get(place.as_ref()).map(SharedString::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whoever_wrote_it_can_read_it() {
        let words = Words::from([("chat:1".into(), "Do not tell Bob, but".into())]);
        let mine = Locker::new(&[1; 32]);
        let sealed = seal(&mine, &words);
        assert_eq!(open(&mine, &sealed), Some(words));
        assert_eq!(open(&Locker::new(&[2; 32]), &sealed), None);
        assert!(!String::from_utf8_lossy(&sealed).contains("Bob"));
    }
}
