//! Keeps the hub up to date, and gives the apps at home their new versions.
//!
//! [`Updates`] looks once a day whether there is a new version, gets it, and checks who made it (`hub-release`). At
//! night, when nobody is in a call, it asks the hub to stop. Then [`Updates::hand_over`] leaves the rest to the
//! program that keeps the hub running (`hub-keeper`): a copy of the data, the new programs, and the way back.
//!
//! Apps never look for new versions themselves. They follow their hub, which hands them the app that was made together
//! with it. So only one device in a home asks somebody on the internet, and an app is never newer than its hub.

mod apps;
mod books;
mod passing;
mod routes;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex as QuickMutex, MutexGuard},
    time::Duration,
};

use anyhow::{Context, bail, ensure};
use futures::future::BoxFuture;
use hub_home::{Entry, Home, Journal};
use hub_keeper::{Aside, SERVER, Step, Update, file_name};
use hub_live::{Live, To};
use hub_protocol::updates::{Doing, LastUpdate, NewVersion, UPDATES, Updates as Overview};
use hub_release::{Part, Release, Sealed, Source, version};
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime, civil::time, tz::TimeZone};
use tokio::sync::{Mutex, Notify};

pub use routes::{open_router, router};

use books::Books;
use passing::Passing;

/// How often to look, and how soon again when nobody answered.
const EVERY: SignedDuration = SignedDuration::from_hours(24);
const AGAIN: SignedDuration = SignedDuration::from_hours(3);
/// A hub that is only on by day never sees the night. It installs what has waited this long right after it was started.
const WAITED: SignedDuration = SignedDuration::from_hours(20);
/// Nobody goes back this long after an update.
const KEEPS_COPY: SignedDuration = SignedDuration::from_hours(3 * 24);
/// For the log, the programs, and whatever else the computer needs.
const SPARE: u64 = 300_000_000;

/// Everything this needs to know about its hub.
pub struct Setup {
    pub source: Source,
    /// The programs of the hub. `None` if nobody keeps it running, so nobody could replace them.
    pub programs: Option<Update>,
    pub data: PathBuf,
    /// What an update never changes, see [`Aside`].
    pub left_out: &'static [&'static str],
    pub home: Home,
    pub journal: Journal,
    pub live: Live,
    /// Whether somebody would notice if the hub were gone for a minute, such as in a call.
    pub is_busy: Box<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>,
    /// How many bytes still fit into a folder.
    pub room: fn(&Path) -> Option<u64>,
}

#[derive(Clone)]
pub struct Updates(Arc<Inner>);

struct Inner {
    setup: Setup,
    books: Books,
    now: QuickMutex<Now>,
    /// Held while something is done about it, so that two people who press the same button do it once.
    busy: Mutex<()>,
    leaves: Notify,
    apps: Mutex<()>,
    passing: Passing,
}

struct Now {
    /// Newer than this hub.
    newest: Option<Release>,
    doing: Doing,
    trouble: Option<String>,
}

impl Updates {
    pub fn open(setup: Setup) -> anyhow::Result<Self> {
        let books = Books::open(&setup.data.join("updates"))?;
        if let Some(this) = books.this() {
            passing::tidy(&books.packages(), &this);
        }
        let newest = books.newest().filter(|release| release.version > version());
        let is_ready = |release: &Release| {
            // They are gone from there as soon as they were tried.
            let is_there = |programs: &Update| programs.new_programs().join(file_name(SERVER)).exists();
            setup.programs.as_ref().is_some_and(is_there) && books.read().ready.as_ref() == Some(&release.version)
        };
        let doing = match &newest {
            Some(release) if is_ready(release) => Doing::Ready { at: None },
            _ => Doing::Nothing,
        };
        let now = QuickMutex::new(Now { newest, doing, trouble: None });
        Ok(Self(Arc::new(Inner {
            setup,
            books,
            now,
            busy: Mutex::default(),
            leaves: Notify::new(),
            apps: Mutex::default(),
            passing: Passing::default(),
        })))
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut Now)) {
        change(&mut self.now());
        self.0.setup.live.tell(To::Everyone, UPDATES);
    }

    /// Why this hub cannot replace itself.
    fn obstacle(&self) -> Option<&'static str> {
        match &self.0.setup.programs {
            _ if !hub_release::trusts_somebody() => {
                Some("This hub was built from source, so it can't update automatically.")
            }
            None => Some("This hub wasn't installed with the setup program, so it can't update automatically."),
            Some(programs) if !programs.is_possible() => {
                Some("The hub has no permission to change its own programs. Update it the way it was installed.")
            }
            Some(_) => None,
        }
    }

    /// The release that this hub runs. None if it was built from source, or if the hub has not seen it yet.
    pub fn this(&self) -> Option<Release> {
        self.0.books.this()
    }

    pub fn overview(&self) -> Overview {
        let books = self.0.books.read();
        let state = self.0.setup.programs.as_ref().and_then(Update::state);
        let failed = |release: &Release| {
            let version = release.version.to_string();
            state.as_ref().is_some_and(|state| state.to == version && went_back(state) && !state.interrupted)
        };
        let now = self.now();
        Overview {
            version: hub_release::VERSION.into(),
            news: self.0.books.this().map(|release| release.news).unwrap_or_default(),
            obstacle: self.obstacle().map(Into::into),
            automatic: books.automatic,
            next: now.newest.as_ref().map(|release| NewVersion {
                version: release.version.to_string(),
                made: release.made,
                news: release.news.clone(),
                bytes: release.package(Part::Hub).map_or(0, |package| package.download.size),
                failed: failed(release),
            }),
            doing: now.doing,
            looked_at: books.looked_at,
            trouble: now.trouble.clone(),
            last: state.as_ref().filter(|state| state.step == Step::Proven || went_back(state)).map(|state| {
                LastUpdate {
                    from: state.from.clone(),
                    to: state.to.clone(),
                    at: state.at,
                    went_back: went_back(state).then(|| state.reason.clone().unwrap_or_default()),
                }
            }),
        }
    }

    pub fn set_automatic(&self, on: bool) -> anyhow::Result<()> {
        self.0.books.change(|books| books.automatic = on)?;
        self.change(|now| {
            if let Doing::Ready { at } = &mut now.doing {
                *at = None;
            }
        });
        Ok(())
    }

    /// Asks whether there is something new.
    pub async fn look(&self) -> anyhow::Result<()> {
        let _alone = self.0.busy.lock().await;
        self.look_alone().await
    }

    async fn look_alone(&self) -> anyhow::Result<()> {
        ensure!(hub_release::trusts_somebody(), "this hub does not know whose versions to trust");
        let before = self.now().doing;
        self.change(|now| (now.doing, now.trouble) = (Doing::Looking, None));
        let found = self.0.setup.source.next(&version(), Sealed::open).await;
        self.say_looked(match &found {
            Ok(_) | Err(hub_release::Error::Nothing) => None,
            Err(error) => Some(error.to_string()),
        })
        .await;
        match found {
            Ok((sealed, release)) if release.version > version() => {
                self.0.books.set_newest(&sealed)?;
                self.0.books.change(|books| books.looked_at = Some(Timestamp::now()))?;
                let is_ready = matches!(before, Doing::Ready { .. })
                    && self.now().newest.as_ref().is_some_and(|known| known.version == release.version);
                self.change(|now| {
                    now.newest = Some(release);
                    now.doing = if is_ready { before } else { Doing::Nothing };
                });
                Ok(())
            }
            // The one that was newer may have been taken back.
            Ok(_) | Err(hub_release::Error::Nothing) => {
                self.0.books.change(|books| books.looked_at = Some(Timestamp::now()))?;
                self.change(|now| (now.newest, now.doing) = (None, Doing::Nothing));
                Ok(())
            }
            Err(error) => {
                let error = anyhow::Error::new(error).context("The hub couldn't check for updates");
                self.change(|now| (now.doing, now.trouble) = (before, Some(format!("{error:#}"))));
                Err(error)
            }
        }
    }

    async fn say_looked(&self, problem: Option<String>) {
        let said = match problem {
            None => Entry::hub("updates", "Checked for updates"),
            Some(problem) => Entry::hub("updates", "Couldn't check for updates")
                .failed(problem)
                .next(Timestamp::now().saturating_add(AGAIN).unwrap_or(Timestamp::MAX)),
        };
        self.say(
            said.because("The hub checks once a day"),
            "A request for the newest version, without details about your home",
        )
        .await;
    }

    /// Writes down what was done, and where the hub asked for it.
    async fn say(&self, said: Entry, asked: &str) {
        let said = match self.0.setup.source.host() {
            Some(host) => said.sent(host, asked),
            None => said,
        };
        self.0.setup.journal.write(None, said).await;
    }

    /// Gets the newest version, so that it only has to be put in place. Does nothing if it is here already.
    async fn get(&self) -> anyhow::Result<()> {
        if matches!(self.now().doing, Doing::Ready { .. }) {
            return Ok(());
        }
        let programs = self.0.setup.programs.as_ref().context("this hub can't update itself")?;
        let release = self.now().newest.clone().context("there is no update")?;
        let package = &release.package(Part::Hub)?.download;
        self.change(|now| (now.doing, now.trouble) = (Doing::Getting { done: 0. }, None));
        tracing::info!("Getting version {}", release.version);
        let file = programs.folder().join("package");
        let mut told = 0.;
        let heard = |bytes: u64| {
            let done = bytes as f32 / package.size.max(1) as f32;
            if done - told >= 0.01 {
                told = done;
                self.change(|now| now.doing = Doing::Getting { done });
            }
        };
        let got = async {
            self.0.setup.source.fetch(&release.version, package, &file, heard).await?;
            let new = programs.new_programs();
            tokio::task::spawn_blocking(move || hub_release::unpack(&file, &new)).await??;
            tokio::fs::remove_file(programs.folder().join("package")).await?;
            self.0.books.change(|books| {
                books.ready = Some(release.version.clone());
                books.ready_at = Some(Timestamp::now());
            })
        };
        if let Err(error) = got.await {
            let error = error.context("The hub couldn't download the update");
            self.change(|now| (now.doing, now.trouble) = (Doing::Nothing, Some(format!("{error:#}"))));
            return Err(error);
        }
        self.change(|now| now.doing = Doing::Ready { at: None });
        let mut said = Entry::hub("download-update", format!("Downloaded version {}", release.version));
        if self.0.books.read().automatic {
            said = said.because("Automatic updates are turned on");
        }
        self.say(said, "A request for this version").await;
        Ok(())
    }

    /// Gets the newest version if none is here yet, and asks the hub to stop for it. The hub comes back by itself.
    pub async fn install(&self) -> anyhow::Result<()> {
        let _alone = self.0.busy.lock().await;
        if let Some(obstacle) = self.obstacle() {
            bail!(obstacle);
        }
        // There may be an even newer one by now, such as after one that did not work.
        if !matches!(self.now().doing, Doing::Ready { .. }) {
            self.look_alone().await?;
        }
        self.get().await?;
        if let Err(error) = self.has_room().await {
            self.change(|now| now.trouble = Some(format!("{error:#}")));
            return Err(error);
        }
        self.change(|now| now.doing = Doing::Installing);
        // The apps hear of it before the hub is gone.
        tokio::time::sleep(Duration::from_secs(1)).await;
        self.0.leaves.notify_one();
        Ok(())
    }

    async fn has_room(&self) -> anyhow::Result<()> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let Setup { data, left_out, room, .. } = &this.0.setup;
            let needed = Aside::new(data, *left_out).size()? + SPARE;
            match room(data) {
                Some(free) if free < needed => {
                    let missing = (needed - free).div_ceil(1_000_000);
                    bail!(
                        "There isn't enough space to back up your data before the update. {missing} MB more are needed."
                    )
                }
                _ => Ok(()),
            }
        })
        .await?
    }

    /// Waits until the hub should stop for an update.
    pub async fn wants_to_leave(&self) {
        self.0.leaves.notified().await;
    }

    /// After the hub has stopped: says that the new version may come as soon as this program is gone.
    pub fn hand_over(&self) -> anyhow::Result<()> {
        let Setup { data, left_out, programs, .. } = &self.0.setup;
        let programs = programs.as_ref().context("this hub can't update itself")?;
        let to = self.0.books.read().ready.context("the update hasn't been downloaded")?;
        // The new version asks again soon, because this one may only be a step on the way to the newest.
        self.0.books.change(|books| books.looked_at = None)?;
        Ok(programs.is_ready(hub_release::VERSION, &to.to_string(), data, Some(left_out))?)
    }

    /// Looks for new versions and installs them at night. Never ends.
    pub async fn work(self) {
        let started = Timestamp::now();
        let (mut next_look, mut next_try) = (started + SignedDuration::from_mins(2), started);
        let mut minutes = tokio::time::interval(Duration::from_secs(60));
        minutes.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            minutes.tick().await;
            self.tidy();
            if self.obstacle().is_some() {
                continue;
            }
            let books = self.0.books.read();
            let now = Timestamp::now();
            let is_due = books.looked_at.is_none_or(|looked| now.duration_since(looked) > EVERY);
            if is_due && now >= next_look {
                next_look = now + AGAIN;
                if let Err(error) = self.look().await {
                    tracing::warn!("{error:#}");
                }
            }
            if !books.automatic || self.overview().next.is_none_or(|next| next.failed) {
                continue;
            }
            if self.now().doing == Doing::Nothing && now >= next_try {
                next_try = now + AGAIN;
                let _alone = self.0.busy.lock().await;
                if let Err(error) = self.get().await {
                    tracing::warn!("{error:#}");
                }
            }
            self.install_when_quiet(started).await;
        }
    }

    async fn install_when_quiet(&self, started: Timestamp) {
        let Doing::Ready { at } = self.now().doing else { return };
        let now = Timestamp::now();
        let Some(at) = at else {
            let waited = self.0.books.read().ready_at.is_some_and(|since| started.duration_since(since) > WAITED);
            let at = if waited {
                now + SignedDuration::from_mins(2)
            } else {
                at_night(&now.to_zoned_datetime(self.zone().await))
            };
            return self.change(|now| now.doing = Doing::Ready { at: Some(at) });
        };
        if now < at || (self.0.setup.is_busy)().await {
            return;
        }
        tracing::info!("Installing the new version");
        if let Err(error) = self.install().await {
            tracing::warn!("{error:#}");
            // There may be room tomorrow.
            self.change(|now| now.doing = Doing::Ready { at: None });
        }
    }

    /// The hub may stand somewhere with the clock of another place, or without any.
    async fn zone(&self) -> TimeZone {
        let named = self.0.setup.home.time_zone().await.ok().flatten();
        named.and_then(|name| TimeZone::get(&name).ok()).unwrap_or_else(TimeZone::system)
    }

    /// Nobody needs the copy of the data for long.
    fn tidy(&self) {
        let Setup { data, left_out, programs, .. } = &self.0.setup;
        let aside = Aside::new(data, *left_out);
        let state = programs.as_ref().and_then(Update::state);
        let is_old = state.is_none_or(|state| Timestamp::now().duration_since(state.at) > KEEPS_COPY);
        if is_old
            && aside.exists()
            && let Err(error) = aside.forget()
        {
            tracing::warn!(%error, "the copy from before the last update is still there");
        }
    }
}

fn went_back(state: &hub_keeper::State) -> bool {
    matches!(state.step, Step::GoneBack | Step::ProgramsBack | Step::Over)
}

/// Some time between three and five in the coming night, so that not all hubs ask for everything at once.
fn at_night(now: &ZonedDateTime) -> Timestamp {
    let minutes = (uuid::Uuid::new_v4().as_u128() % 120) as i64;
    let three = now.with().time(time(3, 0, 0, 0)).build().unwrap_or_else(|_| now.clone());
    let tonight = &three + minutes.minutes();
    if tonight > *now { tonight } else { &tonight + 1.day() }.timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_night_is_the_next_one() {
        for (now, day) in [
            ("2026-12-24T14:00[Europe/Oslo]", "2026-12-25"),
            ("2026-12-24T01:00[Europe/Oslo]", "2026-12-24"),
            ("2026-12-24T06:00[Europe/Oslo]", "2026-12-25"),
            // The clock goes back in this night.
            ("2026-10-24T20:00[Europe/Oslo]", "2026-10-25"),
        ] {
            let now: ZonedDateTime = now.parse().unwrap();
            for _ in 0..50 {
                let at = at_night(&now).to_zoned_datetime(now.time_zone().clone());
                assert_eq!(at.date().to_string(), day, "{now}");
                assert!((3..5).contains(&at.hour()), "{at}");
            }
        }
    }
}
