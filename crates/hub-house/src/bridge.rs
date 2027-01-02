//! Other apps at home use what is in the hub, such as Apple Home, Google Home and Alexa. For them the hub is one Matter
//! device that everything belongs to (`hub_matter::bridge`).
//!
//! The hub says which devices they see, and that is kept here, so that the apps work without it. How each of them looks there
//! comes from its row (`matter::bridged`), and what somebody wants there goes the same way as what somebody wants in the
//! hub's own app. So it counts as set by hand, and is in the history.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use hub_house_line::{InOtherApps, News, OtherAppsNow, Row};
use hub_matter::{
    Code, Datagram, Wire,
    bridge::{About, Bridge, FIRST, Finds, Now, Wish},
};
use hub_protocol::house::{ChangeOtherApps, Invitation, OtherApp, OtherApps};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{
        Notify,
        broadcast::error::{RecvError, TryRecvError},
        mpsc, watch,
    },
    time::{sleep, timeout},
};

use crate::{
    SmartHome, SmartHomeError,
    home::refused,
    house::Registered,
    lan::{Announcer, Lan, look_around},
    matter::{bridged, wanted},
    store::Store,
};

/// Alexa looks for devices only here.
const PORT: u16 = 5540;
/// Where it is kept what other apps see.
const KEPT: &str = "other_apps";
/// Who started something, for the history.
const OTHER_APP: &str = "Another app";
/// Several things often change at once, such as the lamps of a scene.
const TOGETHER: Duration = Duration::from_millis(50);
/// The bridge answers at once, and the disk of a small computer not always.
const WITHIN: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_secs(30);

/// What the hub has said about it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    is_on: bool,
    rows: Vec<InOtherApps>,
    /// The number that each of them has there, also of those that are gone: an app would take another one with the same
    /// number for the one that it knew.
    numbers: BTreeMap<String, u16>,
}

impl Kept {
    fn show(&mut self, rows: Vec<InOtherApps>) {
        let mut next = self.numbers.values().max().map_or(FIRST, |last| last.saturating_add(1));
        for one in &rows {
            self.numbers.entry(one.row.clone()).or_insert_with(|| {
                next = next.saturating_add(1);
                next - 1
            });
        }
        self.rows = rows;
    }
}

#[derive(Default)]
pub(crate) struct Bridged {
    kept: Mutex<Kept>,
    runs: watch::Sender<Option<Arc<Bridge>>>,
    /// The code with which an app can add the hub now.
    invitation: Mutex<Option<Invitation>>,
    problem: Mutex<Option<String>>,
    /// Something is different about what is kept.
    changed: Notify,
}

impl Bridged {
    /// As it was.
    pub fn load(store: &Store) -> Self {
        let kept = store.rules(KEPT).unwrap_or_else(|error| {
            tracing::error!(%error, "It's unknown what other apps may see");
            None
        });
        Self { kept: Mutex::new(kept.unwrap_or_default()), ..Self::default() }
    }

    /// Whether this is the code with which another app can add the hub.
    pub fn is_own(&self, code: &Code) -> bool {
        let invitation = self.invitation.lock();
        invitation.as_ref().and_then(|own| Code::read(&own.qr).ok()).is_some_and(|own| own.is_of_same_device(code))
    }

    fn now(&self) -> Option<Now> {
        self.runs.borrow().as_ref().map(|bridge| bridge.now().borrow().clone())
    }
}

impl SmartHome {
    /// How it stands with other apps, after this has changed.
    pub async fn other_apps(&self, change: ChangeOtherApps) -> Result<OtherAppsNow, SmartHomeError> {
        let all = &self.0.bridged;
        if let Some(is_on) = change.is_on {
            self.keep_bridged(|kept| kept.is_on = is_on)?;
        }
        if change.invite == Some(true) || change.remove.is_some() {
            let mut runs = all.runs.subscribe();
            let bridge = timeout(WITHIN, runs.wait_for(Option::is_some)).await.ok().and_then(Result::ok);
            let Some(bridge) = bridge.and_then(|bridge| bridge.clone()) else {
                let why = all.problem.lock().clone();
                return refused(why.unwrap_or_else(|| "Turn on other apps first".into()));
            };
            if let Some(app) = change.remove {
                bridge.remove(app);
                let is_gone = |now: &Now| now.apps.iter().all(|one| one.number != app);
                let _ = timeout(WITHIN, bridge.now().wait_for(is_gone)).await;
            }
            if change.invite == Some(true) {
                let hub_matter::Invitation { qr, digits, lasts } = bridge.invite();
                let _ = timeout(WITHIN, bridge.now().wait_for(|now| now.is_open)).await;
                let until = Timestamp::now() + SignedDuration::try_from(lasts).unwrap_or_default();
                *all.invitation.lock() = Some(Invitation { qr, digits, until });
            }
        } else if change.invite == Some(false)
            && let Some(bridge) = &*all.runs.borrow()
        {
            bridge.close();
            all.invitation.lock().take();
        }
        if change != ChangeOtherApps::default() {
            self.tell(News::OtherApps);
        }
        Ok(self.other_apps_now())
    }

    fn other_apps_now(&self) -> OtherAppsNow {
        let all = &self.0.bridged;
        let (kept, now) = (all.kept.lock().clone(), all.now().unwrap_or_default());
        let apps = now.apps.into_iter().map(|app| OtherApp {
            number: app.number,
            vendor: app.vendor,
            home: Some(app.label).filter(|label| !label.trim().is_empty()),
        });
        let invitation = all.invitation.lock().clone().filter(|_| now.is_open);
        let problem = all.problem.lock().clone().filter(|_| kept.is_on);
        let now = OtherApps { is_on: kept.is_on, apps: apps.collect(), invitation, devices: Vec::new(), problem };
        OtherAppsNow { now, rows: kept.rows.into_iter().map(|one| one.row).collect() }
    }

    /// Other apps see these from now on.
    pub fn in_other_apps(&self, rows: Vec<InOtherApps>) -> Result<(), SmartHomeError> {
        self.keep_bridged(|kept| kept.show(rows))
    }

    fn keep_bridged(&self, change: impl FnOnce(&mut Kept)) -> Result<(), SmartHomeError> {
        let mut kept = self.0.bridged.kept.lock();
        let mut new = kept.clone();
        change(&mut new);
        if new != *kept {
            self.0.store.keep_rules(KEPT, &new)?;
            *kept = new;
            self.0.bridged.changed.notify_one();
        }
        Ok(())
    }

    /// Is a device for other apps whenever somebody wants that. Never returns.
    pub async fn live_with_other_apps(self) {
        loop {
            while !self.0.bridged.kept.lock().is_on {
                self.0.bridged.changed.notified().await;
            }
            let lives = self.be_bridge().await;
            self.0.bridged.runs.send_replace(None);
            self.0.bridged.invitation.lock().take();
            let problem = lives.err().map(|error| format!("{error:#}"));
            if let Some(problem) = &problem {
                tracing::warn!(problem, "Other apps can't use the hub");
            }
            self.0.bridged.problem.lock().clone_from(&problem);
            self.tell(News::OtherApps);
            if problem.is_some() {
                sleep(PAUSE).await;
            }
        }
    }

    /// Until nobody wants that any more.
    async fn be_bridge(&self) -> anyhow::Result<()> {
        let all = &self.0.bridged;
        let secrets = self.secrets();
        let kept = secrets.bridge()?;
        let lan = Lan::open(PORT).await?;
        let port = lan.port().unwrap_or(PORT);
        // The others find it anyway.
        let problem = (port != PORT).then(|| {
            "Alexa can't find the hub, because another program on the hub's computer uses the port that Alexa needs".into()
        });
        *all.problem.lock() = problem;
        let (to_apps, goes) = mpsc::unbounded_channel();
        let (came, from_apps) = mpsc::unbounded_channel();
        let wire = Wire { to_devices: to_apps, from_devices: from_apps, reaches: None };
        let (wishes, mut wished) = mpsc::unbounded_channel();
        let about = About {
            name: "Private Home Hub".into(),
            maker: "Private Home Hub".into(),
            version: option_env!("HOMEHUB_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")).into(),
            serial: self.serial()?,
        };
        let finds = finds(look_around()?);
        let bridge = Arc::new(Bridge::start(about, kept, secrets.keep_bridge(), port, wire, finds, wishes)?);
        bridge.show(self.shown());
        all.runs.send_replace(Some(bridge.clone()));
        let announce = async {
            let mut announcer = Announcer::new(port)?;
            let mut now = bridge.now();
            loop {
                announcer.say(&now.borrow_and_update().services);
                self.tell(News::OtherApps);
                now.changed().await?;
            }
        };
        let show = async {
            let (_, mut news) = self.follow();
            loop {
                tokio::select! {
                    news = news.recv() => match news {
                        // What is only in them doesn't show elsewhere.
                        Ok(News::Said { .. } | News::Rules { .. } | News::Network | News::OtherApps) => continue,
                        Ok(_) | Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    },
                    () = all.changed.notified() => {}
                }
                if !all.kept.lock().is_on {
                    return;
                }
                sleep(TOGETHER).await;
                // Whatever came meanwhile is in there, too.
                while !matches!(news.try_recv(), Err(TryRecvError::Empty | TryRecvError::Closed)) {}
                bridge.show(self.shown());
            }
        };
        let hear = async {
            while let Some(wish) = wished.recv().await {
                self.wanted_elsewhere(&wish);
            }
        };
        tokio::select! {
            ended = announce => ended,
            () = show => Ok(()),
            () = hear => anyhow::bail!("The part of the hub for other apps has stopped"),
            () = carry(&lan, goes, came) => Ok(()),
        }
    }

    /// The same for as long as it is the same hub.
    fn serial(&self) -> anyhow::Result<String> {
        const SERIAL: &str = "serial";
        if let Some(serial) = self.0.store.rules(SERIAL)? {
            return Ok(serial);
        }
        let new = uuid::Uuid::new_v4().simple().to_string();
        self.0.store.keep_rules(SERIAL, &new)?;
        Ok(new)
    }

    /// Everything that other apps see, as it is now.
    fn shown(&self) -> Vec<hub_matter::bridge::Bridged> {
        let Kept { rows, numbers, .. } = self.0.bridged.kept.lock().clone();
        let keys: BTreeSet<&str> = rows.iter().map(|one| one.row.as_str()).collect();
        let now: BTreeMap<String, Row> = self.every_row(|key| keys.contains(key));
        let shown = rows.iter().filter_map(|one| bridged(*numbers.get(&one.row)?, now.get(&one.row)?, &one.name));
        shown.collect()
    }

    /// Does what somebody wants in another app.
    fn wanted_elsewhere(&self, wish: &Wish) {
        let row = {
            let kept = self.0.bridged.kept.lock();
            let is_there = |one: &&InOtherApps| kept.numbers.get(&one.row) == Some(&wish.endpoint);
            kept.rows.iter().find(is_there).map(|one| one.row.clone())
        };
        let Some(key) = row else { return };
        let Some(row) = self.every_row(|one| one == key).remove(&key) else { return };
        let commands = wanted(&row, wish.cluster, &wish.wants, Timestamp::now());
        let (home, endpoint) = (self.clone(), wish.endpoint);
        tokio::spawn(async move {
            let mut works = !commands.is_empty();
            for command in commands {
                if let Err(error) = home.order_as(&key, &command, OTHER_APP).await {
                    tracing::debug!(%error, key, "What somebody wanted in another app didn't work");
                    works = false;
                    break;
                }
            }
            if !works && let Some(bridge) = &*home.0.bridged.runs.borrow() {
                // The app believes that it did.
                bridge.refuse(endpoint);
            }
        });
    }
}

/// Looks for an app under the name that it has in its own network.
fn finds(there: watch::Receiver<Vec<Registered>>) -> Finds {
    Box::new(move |name| {
        let mut there = there.clone();
        let is_it = move |all: &Vec<Registered>| all.iter().any(|one| one.name() == name && one.place.is_some());
        Box::pin(async move {
            let all = timeout(WITHIN, there.wait_for(&is_it)).await.ok()?.ok()?;
            all.iter().find(|one| is_it(&vec![(*one).clone()]))?.place.map(|place| place.address)
        })
    })
}

/// Brings messages to the apps, and theirs here.
async fn carry(lan: &Lan, mut goes: mpsc::UnboundedReceiver<Datagram>, came: mpsc::UnboundedSender<Datagram>) {
    loop {
        tokio::select! {
            datagram = goes.recv() => {
                let Some(datagram) = datagram else { return };
                if let Err(error) = lan.send(&datagram).await {
                    tracing::debug!(%error, address = %datagram.address, "A message to another app can't be sent");
                }
            }
            datagram = lan.receive() => drop(came.send(datagram)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_keeps_its_number_for_good() {
        let one = |row: &str| InOtherApps { row: row.into(), name: row.into() };
        let mut kept = Kept::default();
        kept.show(vec![one("lamp"), one("blind")]);
        assert_eq!((kept.numbers["lamp"], kept.numbers["blind"]), (FIRST, FIRST + 1));
        kept.show(vec![one("blind")]);
        kept.show(vec![one("door"), one("blind"), one("lamp")]);
        let numbers = ["lamp", "blind", "door"].map(|row| kept.numbers[row]);
        assert_eq!(numbers, [FIRST, FIRST + 1, FIRST + 2], "the door doesn't take the place of the lamp");
        assert_eq!(kept.rows.len(), 3);
    }
}
