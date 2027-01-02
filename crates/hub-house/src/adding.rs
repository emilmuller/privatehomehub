//! Adds new devices, removes them, and lets other apps have them as well.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::Duration,
};

use hub_matter::{AddError, Code, Introduction, Networks, New, Place, Step, Way};
use hub_protocol::house::{AddDevice, Adding, AirReport, AirTask, AirTasks, Invitation, Removed, Stage, Wifi};
use hub_thread::Antenna;
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use tokio::{
    sync::{mpsc, watch},
    task::AbortHandle,
    time::timeout,
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    Matter, SmartHome, SmartHomeError,
    air::Air,
    home::refused,
    house::{Around, OWN_NUMBERS},
};

/// So long, somebody can search for the button that a device needs.
const LOOKS: Duration = Duration::from_secs(5 * 60);
/// Until the antenna is in its network, which may be a new one.
const JOINS: Duration = Duration::from_secs(25);
/// Until a new device has said what it is.
const SPEAKS: Duration = Duration::from_secs(30);
const NOT_FOUND: &str =
    "The device wasn't found. Check that it has power and is ready to be added, and stay close to it";

/// Where devices are added, one after the other.
#[derive(Default)]
pub(crate) struct Desk(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// The last one, also when it is over.
    now: Option<(Adding, Option<AbortHandle>)>,
    /// The links to the apps. One that is cancelled still has to tell its device to forget everything.
    airs: HashMap<Uuid, Weak<Air>>,
}

/// Why it wasn't added.
struct Problem {
    words: String,
    needs_wifi: bool,
}

impl From<&str> for Problem {
    fn from(words: &str) -> Self {
        Self { words: words.into(), needs_wifi: false }
    }
}

impl From<AddError> for Problem {
    fn from(error: AddError) -> Self {
        let needs_wifi = matches!(error, AddError::NeedsWifi | AddError::NoNetwork(_) | AddError::WrongPassword(_));
        Self { words: error.to_string(), needs_wifi }
    }
}

impl SmartHome {
    /// Begins to add the device with this code. How far it is, is in the news.
    pub fn add(&self, new: AddDevice) -> Result<Adding, SmartHomeError> {
        let code = match Code::read(&new.code) {
            Ok(code) => code,
            Err(error) => return refused(error.to_string()),
        };
        if self.0.bridged.is_own(&code) {
            return refused("This is the code of your hub. Enter it in the other app, such as Apple Home");
        }
        let Some(matter) = self.0.matter.read().clone() else { return refused("The smart home is still starting") };
        let adding = Adding { id: Uuid::now_v7(), ..Adding::default() };
        let mut desk = self.0.desk.0.lock();
        if let Some((before, work)) = &mut desk.now {
            if matches!(before.stage, Stage::Joins | Stage::Connects | Stage::Appears) {
                return refused("Another device is being added. Try again in a minute");
            }
            if let Some(work) = work.take() {
                work.abort();
            }
        }
        let air = Arc::new(Air::default());
        desk.airs.retain(|_, air| air.strong_count() > 0);
        desk.airs.insert(adding.id, Arc::downgrade(&air));
        let (home, id) = (self.clone(), adding.id);
        let work = tokio::spawn(async move {
            let done = home.bring_in(id, &code, &air, &matter, new.wifi).await;
            air.end();
            home.tell_adding(id, |adding| match done {
                Ok(device) => (adding.stage, adding.device) = (Stage::Added, Some(device)),
                Err(Problem { words, needs_wifi }) => {
                    tracing::info!(problem = %words, "The new device wasn't added");
                    (adding.stage, adding.problem, adding.needs_wifi) = (Stage::Failed, Some(words), needs_wifi);
                }
            });
        });
        desk.now = Some((adding.clone(), Some(work.abort_handle())));
        drop(desk);
        self.tell(hub_house_line::News::Adding { adding: Some(adding.clone()) });
        Ok(adding)
    }

    /// The device that is being added, or that was the last one.
    pub fn adding(&self) -> Option<Adding> {
        self.0.desk.0.lock().now.as_ref().map(|(adding, _)| adding.clone())
    }

    /// Nobody wants to add it any more. The device forgets what it has heard so far.
    pub fn stop_adding(&self) {
        let before = self.0.desk.0.lock().now.take();
        if let Some((_, Some(work))) = before {
            work.abort();
        }
        self.tell(hub_house_line::News::Adding { adding: None });
    }

    /// What an app has to do over Bluetooth to add this device.
    pub async fn air_tasks(&self, adding: Uuid, from: u64) -> AirTasks {
        match self.air(adding) {
            Some(air) => air.tasks(from).await,
            None => AirTasks { first: from, tasks: vec![AirTask::End] },
        }
    }

    /// What it has heard there.
    pub fn air_heard(&self, adding: Uuid, report: AirReport) {
        if let Some(air) = self.air(adding) {
            air.hears(report);
        }
    }

    fn air(&self, adding: Uuid) -> Option<Arc<Air>> {
        self.0.desk.0.lock().airs.get(&adding)?.upgrade()
    }

    fn tell_adding(&self, id: Uuid, change: impl FnOnce(&mut Adding)) {
        let mut desk = self.0.desk.0.lock();
        let Some((adding, _)) = desk.now.as_mut().filter(|(adding, _)| adding.id == id) else { return };
        change(adding);
        let adding = Some(adding.clone());
        drop(desk);
        self.tell(hub_house_line::News::Adding { adding });
    }

    /// Finds the device, adds it, and waits until it has said what it is.
    async fn bring_in(
        &self,
        id: Uuid,
        code: &Code,
        air: &Arc<Air>,
        matter: &Matter,
        wifi: Option<Wifi>,
    ) -> Result<Uuid, Problem> {
        let look = async {
            tokio::select! {
                place = in_network(matter.around.clone(), code) => Way::Network(place),
                packets = air.connect(code) => Way::Bluetooth(packets),
            }
        };
        // The network can get ready in the meantime.
        let (way, thread) = tokio::join!(timeout(LOOKS, look), self.thread(matter));
        let way = way.map_err(|_| NOT_FOUND)?;
        if matches!(way, Way::Network(_)) {
            air.end();
        }
        let known = self.0.secrets.wifi().unwrap_or_default();
        let wifi = wifi.or(known);
        let networks = Networks {
            thread,
            wifi: wifi
                .clone()
                .map(|wifi| hub_matter::Wifi { name: wifi.name, password: Zeroizing::new(wifi.password) }),
        };
        let node = self.new_number();
        let (steps, mut done) = mpsc::unbounded_channel();
        let add = matter.devices.add(New { node, code: code.clone(), way, networks }, steps);
        let mut add = std::pin::pin!(add);
        let mut introduction = Introduction::default();
        loop {
            tokio::select! {
                biased;
                Some(step) = done.recv() => self.tell_adding(id, |adding| match step {
                    Step::Greets => adding.stage = Stage::Greets,
                    Step::Joins(says) => {
                        introduction = says.clone();
                        (adding.stage, adding.maker, adding.name) = (Stage::Joins, says.maker, says.name);
                    }
                    Step::Connects(network) => (adding.stage, adding.network) = (Stage::Connects, network),
                    Step::Appears => adding.stage = Stage::Appears,
                }),
                added = &mut add => {
                    added?;
                    break;
                }
            }
        }
        if let Some(wifi) = wifi
            && let Err(error) = self.0.secrets.keep_wifi(&wifi)
        {
            tracing::warn!(%error, "The Wi-Fi network isn't remembered for the next device");
        }
        let mut news = self.0.news.subscribe();
        let device = self
            .welcome(node, introduction.name.as_deref())
            .map_err(|error| Problem::from(error.to_string().as_str()))?;
        matter.devices.follow(node);
        let speaks = async {
            while !self.has_spoken(device) {
                let _ = news.recv().await;
            }
        };
        // It's in the home either way.
        let _ = timeout(SPEAKS, speaks).await;
        // It may have turned out to be one that was here before.
        let now = self.with_number(node).unwrap_or(device);
        self.tell_adding(id, |adding| adding.was_here = now != device);
        Ok(now)
    }

    /// The Thread network, as soon as the antenna is in it. The first device makes a new one if there is none.
    async fn thread(&self, matter: &Matter) -> Option<Zeroizing<Vec<u8>>> {
        let is_known = self.0.secrets.thread().is_ok_and(|network| network.is_some());
        if !is_known && Antenna::all().map_or(true, |antennas| antennas.is_empty()) {
            return None;
        }
        self.0.wants_thread.notify_one();
        let mut around = matter.around.clone();
        let is_there = timeout(JOINS, around.wait_for(|around| around.has_thread)).await;
        is_there.ok()?.ok()?;
        self.0.secrets.thread().ok().flatten()
    }

    /// A number that no device of this home has.
    fn new_number(&self) -> u64 {
        let devices = self.0.devices.lock();
        loop {
            let mut bytes = [0; 8];
            hub_primitives::random(&mut bytes);
            // Matter uses numbers from 0xFFFF_FFF0_0000_0000 on for other things.
            let number = OWN_NUMBERS + u64::from_le_bytes(bytes) % (0xFFFF_FFEF_0000_0000 - OWN_NUMBERS);
            if devices.values().all(|device| device.known.node != number) {
                return number;
            }
        }
    }

    /// Has a device forget this home, and forgets it as well. What it was is still in the history.
    pub async fn remove(&self, id: Uuid) -> Result<Removed, SmartHomeError> {
        let node = self.0.devices.lock().get(&id).map(|device| device.known.node);
        let Some(node) = node else {
            if self.remove_player(id)? {
                return Ok(Removed { needs_reset: false });
            }
            return self.not_ours(|made, _| made == id, "To remove it, change or delete the automation.");
        };
        let matter = self.0.matter.read().clone();
        let _ = self.stop_update(id, None);
        let mut is_told = false;
        if let Some(matter) = matter {
            match matter.devices.remove(node).await {
                Ok(()) => is_told = true,
                Err(error) => tracing::info!(%error, "A device doesn't hear that it was removed"),
            }
            matter.devices.forget(node);
        }
        self.part_with(id)?;
        Ok(Removed { needs_reset: !is_told })
    }

    /// Lets another app add this device as well. It obeys both afterwards.
    pub async fn invite(&self, id: Uuid) -> Result<Invitation, SmartHomeError> {
        let device = {
            let devices = self.0.devices.lock();
            devices.get(&id).map(|device| (device.known.node, device.made()))
        };
        let Some((node, made)) = device else { return self.not_ours(|known, _| known == id, "Only a Matter device can be shared with other apps") };
        let Some(matter) = self.0.matter.read().clone() else { return refused("The smart home is still starting") };
        match matter.devices.invite(node, made).await {
            Ok(invitation) => {
                let lasts = SignedDuration::try_from(invitation.lasts).unwrap_or_default();
                Ok(Invitation { qr: invitation.qr, digits: invitation.digits, until: Timestamp::now() + lasts })
            }
            Err(error) => refused(format!("The device can't be shared: {error}")),
        }
    }
}

/// Where the device with this code is, as soon as it shows up in a network. Another app has opened it for this home then, or
/// it has a cable.
async fn in_network(mut around: watch::Receiver<Around>, code: &Code) -> Place {
    let is_it = |around: &Around| {
        let mut waiting = around.waiting.iter().filter(|waiting| code.fits(waiting.mark, waiting.made));
        waiting.next().map(|waiting| waiting.place)
    };
    loop {
        if let Some(place) = is_it(&around.borrow_and_update()) {
            tracing::info!("Found the new device in the network");
            return place;
        }
        if around.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
