//! Plays what is in the hub on a TV or a speaker at home: a photo, a slideshow of an album, a video, or music.
//!
//! The hub only says what comes next and where it is. The device gets it through a [`door`] that is there as long as
//! something is playing. How each brand is told is the work of the smart home (`hub-tv`), which also says when somebody
//! does something else with the TV. Then the slideshow is over, and doesn't come back on the screen by itself.

mod door;
mod routes;

use std::{
    collections::{HashMap, hash_map::Entry},
    future::pending,
    pin::pin,
    sync::{Arc, Weak},
    time::Duration,
};

use hub_files::{Files, FilesError, Viewer};
use hub_house_line::Medium;
use hub_live::{Changed, Live, To};
use hub_plugins::{Plugins, PluginsError};
use hub_protocol::{
    File,
    house::{ChangePlaying, HOUSE, PLAYING, Play, Playing},
};
use parking_lot::Mutex;
use tokio::{
    sync::watch,
    task::AbortHandle,
    time::{Instant, sleep_until, timeout},
};
use uuid::Uuid;

use crate::door::Door;
pub use crate::routes::router;

/// How long each photo of a slideshow stays, unless somebody chooses something else.
const SECONDS: u32 = 8;
/// A large photo takes a TV a second or two.
const SHORTEST: u32 = 3;
const LONGEST: u32 = 3600;
const MOST: usize = 2000;
/// Between two photos or videos, a TV plays nothing for a moment.
const SETTLES: Duration = Duration::from_secs(4);
/// So long it may be out of reach, for example because its Wi-Fi is weak, or the smart home gets a new version.
const COMES_BACK: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum PlayingError {
    /// Words for people.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error(transparent)]
    Plugins(#[from] PluginsError),
    #[error("the door for TVs doesn't open: {0}")]
    Door(#[from] std::io::Error),
}

type Result<T, E = PlayingError> = std::result::Result<T, E>;

/// Who wants something to be played. They only play what they can see themselves.
#[derive(Debug, Clone, Copy)]
pub struct Who {
    pub user: Uuid,
    pub person: Uuid,
    pub is_owner: bool,
}

/// What is playing where. Cheap to clone.
#[derive(Clone)]
pub struct PlayingService(Arc<Inner>);

struct Inner {
    files: Files,
    plugins: Plugins,
    live: Live,
    all: Mutex<HashMap<Uuid, Show>>,
    door: tokio::sync::Mutex<Weak<Door>>,
}

/// What one device has to play.
struct Show {
    id: Uuid,
    who: Who,
    files: Arc<[File]>,
    turn: watch::Sender<Turn>,
    runs: AbortHandle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Turn {
    at: usize,
    seconds: u32,
    is_paused: bool,
}

impl Drop for Show {
    fn drop(&mut self) {
        self.runs.abort();
    }
}

impl Show {
    fn about(&self, device: Uuid, asks: Uuid) -> Playing {
        let now = *self.turn.borrow();
        let file = &self.files[now.at];
        let count = |is: fn(&File) -> bool| self.files.iter().any(is);
        Playing {
            device,
            by: self.who.person,
            at: now.at as u32,
            count: self.files.len() as u32,
            seconds: (self.files.len() > 1 && count(File::is_picture)).then_some(now.seconds),
            is_paused: now.is_paused,
            // Others at home see it on the TV, but not what else there is to know about it.
            file: (self.who.user == asks).then_some(file.id),
        }
    }
}

/// What kind of thing it is for a TV, such as `video`. None if no device plays it.
fn kind(file: &File) -> Option<&'static str> {
    if file.is_picture() {
        Some("image")
    } else if file.is_video() {
        Some("video")
    } else {
        file.mime.starts_with("audio/").then_some("audio")
    }
}

impl PlayingService {
    pub fn new(files: Files, plugins: Plugins, live: Live) -> Self {
        let (all, door) = Default::default();
        Self(Arc::new(Inner { files, plugins, live, all, door }))
    }

    /// What is playing right now, for somebody who asks.
    pub fn all(&self, asks: Uuid) -> Vec<Playing> {
        let all = self.0.all.lock();
        let mut all: Vec<_> = all.iter().map(|(device, show)| show.about(*device, asks)).collect();
        all.sort_by_key(|playing| playing.device);
        all
    }

    /// Has a device play these files one after the other, instead of what it played before.
    pub async fn play(&self, who: Who, device: Uuid, play: Play) -> Result<Playing> {
        let Play { files, seconds, at, is_paused } = play;
        if files.is_empty() || files.len() > MOST {
            return refused(format!("Choose between 1 and {MOST} files"));
        }
        let devices = self.0.plugins.devices().await?;
        let on = devices.into_iter().find(|one| one.id == device).ok_or(PluginsError::NotFound)?;
        let viewer = self.viewer(who).await?;
        let mut known = Vec::with_capacity(files.len());
        for id in files {
            let file = self.0.files.file(&viewer, id).await?;
            match kind(&file) {
                Some(kind) if on.details.plays.iter().any(|plays| plays == kind) => known.push(file),
                _ => return refused(format!("{} can't play “{}”", on.name, file.title())),
            }
        }
        let door = self.door().await?;
        let seconds = seconds.unwrap_or(SECONDS).clamp(SHORTEST, LONGEST);
        let at = (at.unwrap_or(0) as usize).min(known.len() - 1);
        let (turn, turns) = watch::channel(Turn { at, seconds, is_paused });
        let files: Arc<[File]> = known.into();
        let (this, its) = (self.clone(), files.clone());
        // The first one right away, so that whoever asked hears why it doesn't work. If two people ask at once, the later
        // one wins.
        let first = medium(&door, viewer, &files[at]);
        // What was there before doesn't go on, but everybody sees it until the device has changed.
        if let Some(before) = self.0.all.lock().get(&device) {
            before.runs.abort();
        }
        if let Err(error) = self.0.plugins.play(device, Some(first)).await {
            self.0.all.lock().remove(&device);
            self.tell();
            return Err(error.into());
        }
        let id = Uuid::new_v4();
        let mut all = self.0.all.lock();
        let runs = tokio::spawn(async move {
            this.run(device, who, &its, turns, at, door).await;
            // Something else may be there already.
            if let Entry::Occupied(show) = this.0.all.lock().entry(device)
                && show.get().id == id
            {
                show.remove();
            }
            this.tell();
        });
        let show = Show { id, who, files, turn, runs: runs.abort_handle() };
        let about = show.about(device, who.user);
        all.insert(device, show);
        drop(all);
        self.tell();
        Ok(about)
    }

    /// Anybody at home may go on to the next one, as with a remote control.
    pub fn change(&self, device: Uuid, change: ChangePlaying) -> Result<()> {
        let all = self.0.all.lock();
        let show = all.get(&device).ok_or_else(nothing)?;
        let count = show.files.len();
        show.turn.send_if_modified(|turn| {
            let before = *turn;
            turn.at = change.at.map_or(turn.at, |at| at as usize % count);
            turn.seconds = change.seconds.map_or(turn.seconds, |seconds| seconds.clamp(SHORTEST, LONGEST));
            turn.is_paused = change.is_paused.unwrap_or(turn.is_paused);
            *turn != before
        });
        drop(all);
        self.tell();
        Ok(())
    }

    pub async fn stop(&self, device: Uuid) -> Result<()> {
        // Nothing comes after it any more, and the TV loses it even if it doesn't listen.
        let was_there = self.0.all.lock().remove(&device).is_some();
        if !was_there {
            return Err(nothing());
        }
        self.tell();
        Ok(self.0.plugins.play(device, None).await?)
    }

    fn tell(&self) {
        self.0.live.tell(To::Everyone, PLAYING);
    }

    /// Anew each time, because somebody may be allowed to see less than an hour ago.
    async fn viewer(&self, who: Who) -> Result<Viewer> {
        Ok(self.0.files.viewer(who.user, who.person, who.is_owner).await?)
    }

    /// One for all devices. It closes when the last one has no use for it any more.
    async fn door(&self) -> Result<Arc<Door>> {
        let mut known = self.0.door.lock().await;
        if let Some(door) = known.upgrade() {
            return Ok(door);
        }
        let door = Arc::new(Door::open(self.0.files.clone()).await?);
        *known = Arc::downgrade(&door);
        Ok(door)
    }

    /// Until it's over. The device has number `shown` already.
    async fn run(
        &self,
        device: Uuid,
        who: Who,
        files: &[File],
        mut turns: watch::Receiver<Turn>,
        mut shown: usize,
        door: Arc<Door>,
    ) {
        let is_slideshow = files.len() > 1 && files.iter().any(File::is_picture);
        loop {
            let (file, begun) = (&files[shown], Instant::now());
            let mut ends = pin!(self.ends(device, file));
            let next = loop {
                let turn = *turns.borrow_and_update();
                if turn.at != shown {
                    break turn.at;
                }
                let waits = is_slideshow && file.is_picture() && !turn.is_paused;
                let enough = async {
                    match waits {
                        true => sleep_until(begun + Duration::from_secs(turn.seconds.into())).await,
                        false => pending().await,
                    }
                };
                let after = shown + 1;
                tokio::select! {
                    changed = turns.changed() => if changed.is_err() { return },
                    () = enough => break after % files.len(),
                    () = &mut ends => {
                        // Somebody does something else with the TV, or this was the last one.
                        if file.is_picture() || (after == files.len() && !is_slideshow) {
                            return;
                        }
                        break after % files.len();
                    }
                }
            };
            shown = next;
            if let Some(show) = self.0.all.lock().get(&device) {
                show.turn.send_modify(|turn| turn.at = next);
            }
            self.tell();
            let shows = async {
                let medium = medium(&door, self.viewer(who).await?, &files[next]);
                Ok::<_, PlayingError>(self.0.plugins.play(device, Some(medium)).await?)
            };
            if let Err(error) = shows.await {
                tracing::info!(%error, "A TV doesn't go on with what it played");
                return;
            }
        }
    }

    /// Returns when the device doesn't play it any more.
    async fn ends(&self, device: Uuid, file: &File) {
        let mut news = self.0.live.listen_for_all();
        let (begun, mut has_played, mut still) = (Instant::now(), false, None::<Instant>);
        // For one that never says so.
        let longest = file.seconds.map(|seconds| begun + Duration::from_secs_f32(seconds.max(0.)) + Duration::from_secs(30));
        loop {
            let all = self.0.plugins.devices().await.unwrap_or_default();
            let Some(now) = all.into_iter().find(|one| one.id == device) else { return };
            let plays = now.reachable && matches!(now.state.as_deref(), Some("playing" | "paused"));
            has_played |= plays;
            still = if plays || !has_played { None } else { Some(still.unwrap_or_else(Instant::now)) };
            let patience = if now.reachable { SETTLES } else { COMES_BACK };
            let over = still.map(|since| since + patience).or(longest.filter(|_| !has_played));
            let hears = async {
                while let Some(changed) = news.next().await {
                    if matches!(&changed, Changed::Topics(topics) if !topics.contains(HOUSE)) {
                        continue;
                    }
                    return;
                }
                // The hub is about to stop.
                pending().await
            };
            match over {
                Some(over) if Instant::now() >= over => return,
                Some(over) => drop(timeout(over - Instant::now(), hears).await),
                None => hears.await,
            }
        }
    }
}

/// The file, as a device hears of it.
fn medium(door: &Door, viewer: Viewer, file: &File) -> Medium {
    let (kind, name) = match kind(file) {
        // Every screen understands that, and the hub makes one of every photo.
        Some("image") => ("image/jpeg".to_owned(), "photo.jpg".to_owned()),
        // The same with another name.
        _ if file.mime == "video/quicktime" => ("video/mp4".to_owned(), "video.mp4".to_owned()),
        _ => {
            let ending: String = file.name.rsplit('.').next().unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).collect();
            (file.mime.clone(), format!("file.{}", ending.to_lowercase()))
        }
    };
    // Nobody wants to read IMG_2041 on the screen.
    let title = if file.is_picture() { String::new() } else { title(&file.name) };
    Medium { port: door.port, path: door.show(viewer, file.id, &name), kind, title }
}

/// Without the ending.
fn title(name: &str) -> String {
    name.rsplit_once('.').map_or(name, |(title, _)| title).to_owned()
}

fn nothing() -> PlayingError {
    PlayingError::Refused("Nothing from the hub is playing there".into())
}

fn refused<T>(words: String) -> Result<T> {
    Err(PlayingError::Refused(words))
}
