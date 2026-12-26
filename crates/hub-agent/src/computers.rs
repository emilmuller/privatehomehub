//! The computers that the AI can work on for somebody. Each has a line of its own to the hub, on which it hears what it
//! should do: calls of the AI, and what the person asks for in an app on another device. Nobody else ever hears that.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use hub_protocol::{
    Device, DeviceKind,
    ai::{
        AiEvent, Computer, Conversation, Freedom, WaitsFor,
        computer::Surroundings,
        computers::{AboutComputer, Ask, ComputerCall, ComputerEvent, ComputerReady, KnownComputer, Told},
    },
    projects::ProjectChange,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::types::Json;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor, lock},
    parcels::Parcels,
    work,
};

/// A computer that is away for so long is off, or the app there is closed.
const GONE_AFTER: Duration = Duration::from_secs(15);

/// Large files and slow networks included.
const LONGEST: Duration = Duration::from_secs(30);

/// The lines to the computers that are on, and what they have not answered yet.
#[derive(Default)]
pub struct Computers {
    /// One that comes back after a moment has two lines until the hub notices that the first one is dead.
    lines: Mutex<HashMap<Uuid, Vec<Line>>>,
    asked: Mutex<HashMap<Uuid, (Uuid, oneshot::Sender<Told>)>>,
    /// Held while a conversation gets a folder.
    pub giving: tokio::sync::Mutex<()>,
    pub parcels: Parcels,
}

struct Line {
    id: Uuid,
    events: mpsc::UnboundedSender<ComputerEvent>,
}

/// Why a computer has not done what somebody asked for.
#[derive(Debug, thiserror::Error)]
pub enum NotDone {
    #[error("There is no such computer")]
    NoSuchComputer,
    #[error("“{0}” is off or not connected")]
    IsOff(String),
    #[error("“{0}” doesn't respond")]
    IsSilent(String),
    /// The words of the computer.
    #[error("{0}")]
    Wrong(String),
    /// Says what would help.
    #[error("{0}")]
    NoneIsReady(String),
    #[error(transparent)]
    Hub(#[from] anyhow::Error),
}

impl Account {
    /// Opens a line to a computer. It counts as on for as long as the second one of these exists.
    pub fn connect_computer(self: &Arc<Self>, device: Uuid) -> (mpsc::UnboundedReceiver<ComputerEvent>, Connected) {
        let (events, line) = mpsc::unbounded_channel();
        let _ = events.send(ComputerEvent::Connected);
        let id = Uuid::now_v7();
        lock(&self.computers.lines).entry(device).or_default().push(Line { id, events });
        let account = self.clone();
        tokio::spawn(async move { account.computer_changed(device).await });
        (line, Connected { account: self.clone(), device, line: id })
    }

    pub fn is_connected(&self, device: Uuid) -> bool {
        lock(&self.computers.lines).contains_key(&device)
    }

    /// Does nothing for a computer that is off. What matters waits in the books until it is back.
    pub fn tell_computer(&self, device: Uuid, event: &ComputerEvent) {
        for line in lock(&self.computers.lines).get(&device).into_iter().flatten() {
            let _ = line.events.send(event.clone());
        }
    }

    pub fn tell_computers(&self, event: &ComputerEvent) {
        for line in lock(&self.computers.lines).values().flatten() {
            let _ = line.events.send(event.clone());
        }
    }

    /// Work that waits for a computer says so when it is off, and goes on when it is back.
    async fn computer_changed(self: &Arc<Self>, device: Uuid) {
        match self.books.waiting_for(device).await {
            Ok(waiting) => waiting.into_iter().for_each(|conversation| self.nudge(conversation)),
            Err(error) => tracing::warn!("Work that waits for a computer cannot be found: {error}"),
        }
    }

    /// It may only be asleep. What runs there goes on once it is back, and nobody can know before.
    async fn computer_left(self: Arc<Self>, device: Uuid) {
        // Connections break and come back all the time.
        tokio::time::sleep(GONE_AFTER).await;
        if self.is_connected(device) || self.hub.is_stopping() {
            return;
        }
        self.computer_changed(device).await;
        self.emit(AiEvent::ComputersChanged);
    }

    /// A computer is ready to work. Returns what waits for it.
    pub async fn computer_ready(
        self: &Arc<Self>,
        device: Uuid,
        ready: ComputerReady,
    ) -> anyhow::Result<Vec<ComputerCall>> {
        let pool = &self.books.pool;
        sqlx::query(
            "insert into computers (device_id, about) values ($1, $2)
             on conflict (device_id) do update set about = excluded.about",
        )
        .bind(device)
        .bind(Json(&ready.about))
        .execute(pool)
        .await?;
        self.commands_that_run(device, &ready.commands);
        self.come_back(device, &ready.folders).await?;
        self.emit(AiEvent::ComputersChanged);
        let waiting: Vec<Uuid> = sqlx::query_scalar(
            "select id from calls where state = 'waiting' and answer is null and waits_for->>'device_id' = $1
             order by id",
        )
        .bind(device.to_string())
        .fetch_all(pool)
        .await?;
        let mut calls = Vec::new();
        for id in waiting.into_iter().filter(|id| !ready.running.contains(id)) {
            let Some(call) = self.books.call(id).await? else { continue };
            let Some(talk) = self.books.talk(call.conversation).await? else { continue };
            let in_sandbox = matches!(call.waits_for, Some(WaitsFor::Computer { in_sandbox: true, .. }));
            let here = talk.shown.computer;
            calls.extend(here.map(|here| work::computer_call(&call, talk.head, &here.folder, in_sandbox)));
        }
        Ok(calls)
    }

    /// Whoever signs in again is somebody new to the hub, on a computer that it knows. The same goes for somebody who has
    /// the app and the helper on one computer. The projects and conversations with a folder there come along.
    async fn come_back(self: &Arc<Self>, device: Uuid, folders: &[String]) -> anyhow::Result<()> {
        if folders.is_empty() {
            return Ok(());
        }
        let Some(here) = self.devices().await?.into_iter().find(|one| one.id == device) else { return Ok(()) };
        let moved = |was: Computer| {
            let is_here = was.name == here.name && was.platform == here.platform && folders.contains(&was.folder);
            let moves = is_here && was.device_id != device && !self.is_connected(was.device_id);
            moves.then_some(Computer { device_id: device, ..was })
        };
        for project in self.projects().await? {
            let Some(computer) = project.computer.and_then(moved) else { continue };
            let change = ProjectChange { computer: Some(computer), ..Default::default() };
            self.change_project(project.id, change, true).await?;
        }
        for (conversation, computer) in self.books.workspaces().await? {
            if let Some(computer) = moved(computer) {
                self.work_there(conversation, Some(&computer)).await?;
            }
        }
        Ok(())
    }

    async fn devices(&self) -> anyhow::Result<Vec<Device>> {
        match self.works_for {
            WorksFor::Person { user, .. } => (self.hub.devices)(user).await,
            _ => Ok(vec![]),
        }
    }

    /// What people hear about work that waits for a computer, with what helps.
    pub async fn why_away(&self, computer: Uuid) -> anyhow::Result<String> {
        let device = self.devices().await?.into_iter().find(|device| device.id == computer);
        Ok(match device {
            Some(Device { name, kind: DeviceKind::Helper, .. }) => {
                format!("“{name}” is off or not connected. This continues when it's back")
            }
            Some(Device { name, .. }) => {
                format!("“{name}” is off, or the app isn't open there. This continues when it's back")
            }
            None => "The computer for this is no longer signed in. Choose another one".into(),
        })
    }

    /// Those that are on come first, and then those that were on last.
    pub async fn known_computers(&self) -> anyhow::Result<Vec<KnownComputer>> {
        let known: Vec<(Uuid, Json<AboutComputer>)> =
            sqlx::query_as("select device_id, about from computers").fetch_all(&self.books.pool).await?;
        let mut known: HashMap<_, _> = known.into_iter().map(|(id, about)| (id, about.0)).collect();
        // One that is not signed in any more is not theirs.
        let computers = self.devices().await?.into_iter().filter_map(|device| {
            let Device { id, name, platform, kind, last_seen_at, .. } = device;
            let is_helper = kind == DeviceKind::Helper;
            let (about, is_on) = (known.remove(&id)?, self.is_connected(id));
            Some(KnownComputer { id, name, platform, is_helper, is_on, last_seen_at, about })
        });
        let mut computers: Vec<_> = computers.collect();
        computers.sort_by_key(|computer| (!computer.is_on, std::cmp::Reverse(computer.last_seen_at)));
        Ok(computers)
    }

    /// Asks one of this person's computers for something, for them. Whether they may have it is up to that computer.
    pub async fn ask_computer(&self, computer: Uuid, ask: Ask) -> Result<Value, NotDone> {
        let known = self.devices().await?.into_iter().find(|device| device.id == computer);
        let name = known.ok_or(NotDone::NoSuchComputer)?.name;
        if !self.is_connected(computer) {
            return Err(NotDone::IsOff(name));
        }
        // What is large takes its time.
        let longest = match &ask {
            Ask::Fetch { parcel, .. } | Ask::Send { parcel, .. } => LONGEST + self.computers.parcels.takes(*parcel),
            _ => LONGEST,
        };
        match self.answer_of(computer, ask, longest).await {
            Some(Told::Well { answer }) => Ok(answer),
            Some(Told::Wrong { why }) => Err(NotDone::Wrong(why)),
            None => Err(NotDone::IsSilent(name)),
        }
    }

    async fn answer_of(&self, computer: Uuid, ask: Ask, longest: Duration) -> Option<Told> {
        let (id, (tell, told)) = (Uuid::now_v7(), oneshot::channel());
        lock(&self.computers.asked).insert(id, (computer, tell));
        self.tell_computer(computer, &ComputerEvent::Ask { id, ask });
        let told = tokio::time::timeout(longest, told).await;
        lock(&self.computers.asked).remove(&id);
        told.ok()?.ok()
    }

    /// Takes what a computer answers. False if nobody has asked it, or not any more.
    pub fn computer_told(&self, device: Uuid, id: Uuid, told: Told) -> bool {
        let mut asked = lock(&self.computers.asked);
        if asked.get(&id).is_none_or(|(computer, _)| *computer != device) {
            return false;
        }
        asked.remove(&id).is_some_and(|(_, tell)| tell.send(told).is_ok())
    }

    /// Where the AI is going to work, after that computer has said that it may.
    pub async fn use_computer(&self, computer: Computer) -> Result<Computer, NotDone> {
        let Computer { device_id, folder, freedom, is_own, .. } = computer;
        let device = self.devices().await?.into_iter().find(|device| device.id == device_id);
        let Device { name, platform, .. } = device.ok_or(NotDone::NoSuchComputer)?;
        let ask = Ask::UseFolder { folder: folder.clone(), freedom: Some(freedom) };
        let freedom: Freedom = understood(self.ask_computer(device_id, ask).await?)?;
        Ok(Computer { device_id, name, folder, platform, freedom, is_own })
    }

    /// What lies in the folder of a conversation. None when the computer does not answer.
    pub async fn look_around(&self, talk: &Conversation) -> Option<Surroundings> {
        /// The person waits for the AI.
        const LONGEST: Duration = Duration::from_secs(5);
        let computer = talk.computer.as_ref().filter(|computer| self.is_connected(computer.device_id))?;
        let ask = Ask::LookAround { conversation: talk.id, folder: computer.folder.clone() };
        match self.answer_of(computer.device_id, ask, LONGEST).await? {
            Told::Well { answer } => serde_json::from_value(answer).ok(),
            Told::Wrong { why } => {
                tracing::info!("The AI does not know what lies in a folder: {why}");
                None
            }
        }
    }
}

pub fn understood<T: DeserializeOwned>(answer: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(answer)?)
}

/// A computer counts as on for as long as this exists.
pub struct Connected {
    account: Arc<Account>,
    device: Uuid,
    line: Uuid,
}

impl Drop for Connected {
    fn drop(&mut self) {
        let mut lines = lock(&self.account.computers.lines);
        let Some(mine) = lines.get_mut(&self.device) else { return };
        mine.retain(|line| line.id != self.line);
        if mine.is_empty() {
            lines.remove(&self.device);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(self.account.clone().computer_left(self.device));
            }
        }
    }
}
