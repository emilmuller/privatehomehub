//! The computers that the AI can work on for somebody. Each has a line of its own to the hub, on which it hears what it
//! should do: calls of the AI, and what the person asks for in an app on another device. Nobody else ever hears that.
//!
//! One that somebody else lets them use is like their own here, see [`lending`](crate::lending).

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use hub_protocol::{
    Audience, Device, DeviceKind,
    ai::{
        AiEvent, Computer, Conversation, ConversationState, Freedom, WaitsFor,
        computer::{ComputerNews, RunningCommand, Surroundings},
        computers::{
            AboutComputer, Ask, ComputerCall, ComputerEvent, ComputerReady, ComputerResult, KnownComputer, THE_HUB,
            Told,
        },
    },
    projects::ProjectChange,
};
use hub_web::ApiError;
use jiff::Timestamp;
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::types::Json;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::{Books, NewLetter, Origin, Talk},
    hidden,
    lending::{Reachable, machine},
    parcels::Parcels,
    show, tools, work,
};

/// A computer that is away for so long is off, or the app there is closed.
const GONE_AFTER: Duration = Duration::from_secs(15);

/// Large files and slow networks included.
const LONGEST: Duration = Duration::from_secs(30);

/// Reading all of a large folder.
const LONGEST_WITH_ALL_FILES: Duration = Duration::from_secs(10 * 60);

/// Characters of a result that comes when nobody waits for it any more.
const LONGEST_NEWS: usize = 20_000;

/// The lines to the computers that are on, and what they have not answered yet.
pub struct Computers {
    /// Whatever was before is not known.
    began: Timestamp,
    /// One that comes back after a moment has two lines until the hub notices that the first one is dead.
    lines: Mutex<HashMap<Uuid, Vec<Line>>>,
    /// When the others were on for the last time.
    left: Mutex<HashMap<Uuid, Timestamp>>,
    asked: Mutex<HashMap<Uuid, (Uuid, oneshot::Sender<Told>)>>,
    /// Those of others that this person could use the last time that somebody looked.
    pub lent: Mutex<BTreeSet<Uuid>>,
    /// Which conversations wait for which computer. Whoever they belong to hears that once, until it is back.
    missed: Mutex<BTreeSet<(Uuid, Uuid)>>,
    /// Held while a conversation gets a folder.
    pub giving: tokio::sync::Mutex<()>,
    pub parcels: Parcels,
    /// What the AI does on the hub itself.
    pub the_hub_works: Mutex<Option<JoinHandle<()>>>,
}

impl Default for Computers {
    fn default() -> Self {
        Self {
            began: Timestamp::now(),
            lines: Mutex::default(),
            left: Mutex::default(),
            asked: Mutex::default(),
            lent: Mutex::default(),
            missed: Mutex::default(),
            giving: tokio::sync::Mutex::default(),
            parcels: Parcels::default(),
            the_hub_works: Mutex::default(),
        }
    }
}

struct Line {
    id: Uuid,
    events: mpsc::UnboundedSender<ComputerEvent>,
    /// It is the computer of somebody else, who lets this person use it.
    is_lent: bool,
    /// What it has heard last about who else may use it.
    open_to: Option<ComputerEvent>,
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
    pub fn connect_computer(
        self: &Arc<Self>,
        device: Uuid,
        is_lent: bool,
    ) -> (mpsc::UnboundedReceiver<ComputerEvent>, Connected) {
        let (events, line) = mpsc::unbounded_channel();
        let _ = events.send(ComputerEvent::Connected);
        let id = Uuid::now_v7();
        self.computers.lines.lock().entry(device).or_default().push(Line { id, events, is_lent, open_to: None });
        let account = self.clone();
        tokio::spawn(async move { account.computer_changed(device).await });
        (line, Connected { account: self.clone(), device, line: id })
    }

    pub fn is_connected(&self, device: Uuid) -> bool {
        // The hub begins as soon as there is something to do.
        device == THE_HUB && self.the_hub().is_some() || self.computers.lines.lock().contains_key(&device)
    }

    /// Since when a computer is off, for all that anybody can tell. Connections break and come back all the time, so it is
    /// an error for a moment, with how long to wait before asking again.
    pub fn is_off_since(&self, device: Uuid) -> Result<Timestamp, Duration> {
        let since = self.computers.left.lock().get(&device).copied().unwrap_or(self.computers.began);
        let is_off_for = Timestamp::now().duration_since(since).unsigned_abs();
        match GONE_AFTER.checked_sub(is_off_for) {
            Some(rest) if !rest.is_zero() => Err(rest),
            _ => Ok(since),
        }
    }

    /// Does nothing for a computer that is off. What matters waits in the books until it is back.
    pub fn tell_computer(self: &Arc<Self>, device: Uuid, event: &ComputerEvent) {
        if device == THE_HUB {
            self.wake_the_hub();
        }
        for line in self.computers.lines.lock().get(&device).into_iter().flatten() {
            let _ = line.events.send(event.clone());
        }
    }

    pub fn tell_computers(&self, event: &ComputerEvent) {
        for line in self.computers.lines.lock().values().flatten() {
            let _ = line.events.send(event.clone());
        }
    }

    /// The same for each of this person's own computers. One that knows it already does not hear it again.
    pub fn tell_owned(&self, event: impl Fn(Uuid) -> ComputerEvent) {
        for (device, lines) in &mut *self.computers.lines.lock() {
            let event = event(*device);
            for line in lines.iter_mut().filter(|line| !line.is_lent && line.open_to.as_ref() != Some(&event)) {
                let _ = line.events.send(event.clone());
                line.open_to = Some(event.clone());
            }
        }
    }

    /// Ends the lines to those computers of others that this person may not use any more.
    pub fn hang_up(self: &Arc<Self>, is_over: impl Fn(Uuid) -> bool) {
        let mut gone = Vec::new();
        self.computers.lines.lock().retain(|device, lines| {
            // Without its sender, a line ends.
            lines.retain(|line| !line.is_lent || !is_over(*device));
            if lines.is_empty() {
                gone.push(*device);
            }
            !lines.is_empty()
        });
        for device in gone {
            // Nobody has to wait whether it comes back.
            let long_ago = Timestamp::now().checked_sub(GONE_AFTER).unwrap_or_default();
            self.computers.left.lock().insert(device, long_ago);
            self.commands_that_run(device, &[]);
            let account = self.clone();
            tokio::spawn(async move { account.computer_changed(device).await });
            self.emit(AiEvent::ComputersChanged);
        }
    }

    /// Somebody who has left their desk doesn't see that the computer went to sleep in the middle of the work. Most
    /// computers are back soon, so they only hear of it after a while, and only if they aren't looking.
    pub fn waits_long_for(self: &Arc<Self>, conversation: Uuid, computer: Uuid) {
        const LONG: Duration = Duration::from_secs(5 * 60);
        if !self.computers.missed.lock().insert((computer, conversation)) {
            return;
        }
        let account = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(LONG).await;
            let is_off_for = |since: Timestamp| Timestamp::now().duration_since(since).unsigned_abs();
            let is_still_off = !account.is_connected(computer)
                && account.is_off_since(computer).is_ok_and(|since| is_off_for(since) >= LONG);
            if !is_still_off || account.hub.is_stopping() {
                return;
            }
            if let Err(error) = account.tell_that_it_waits(conversation).await {
                tracing::warn!("Nobody hears that something waits for a computer: {error}");
            }
        });
    }

    async fn tell_that_it_waits(&self, conversation: Uuid) -> anyhow::Result<()> {
        let Some(talk) = self.books.talk(conversation).await? else { return Ok(()) };
        let Conversation { state: ConversationState::Waiting, problem: Some(problem), title, parent, .. } = talk.shown
        else {
            return Ok(());
        };
        if !self.is_in_view(conversation) && !parent.is_some_and(|parent| self.is_in_view(parent)) {
            self.point_to(conversation, &title, &problem, false).await?;
        }
        Ok(())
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
        mut ready: ComputerReady,
        is_lent: bool,
    ) -> anyhow::Result<Vec<ComputerCall>> {
        let pool = &self.books.pool;
        ready.about.is_lent = is_lent;
        if let WorksFor::Person { user, .. } = self.works_for
            && !is_lent
        {
            self.hub.lending.is_on(user, device, &machine(device, &ready.about.machine))?;
        }
        sqlx::query(
            "insert into computers (device_id, about) values ($1, $2)
             on conflict (device_id) do update set about = excluded.about",
        )
        .bind(device)
        .bind(Json(&ready.about))
        .execute(pool)
        .await?;
        self.computers.missed.lock().retain(|(computer, _)| *computer != device);
        self.commands_that_run(device, &ready.commands);
        self.come_back(device, &ready.about.machine, &ready.folders).await?;
        self.names_of_computers().await?;
        self.tell_that_it_is_back(device, &ready.running).await?;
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
            let here = talk.shown.place_on(device);
            let Some(here) = here else { continue };
            calls.push(work::computer_call(&self.books, &call, talk.head, here, in_sandbox).await?);
        }
        Ok(calls)
    }

    /// Conversations that went on without this computer hear that they can use it again. What it is still working on comes
    /// by itself, see [`Self::came_late`].
    async fn tell_that_it_is_back(self: &Arc<Self>, device: Uuid, running: &[Uuid]) -> anyhow::Result<()> {
        let undone = self.books.not_done_by(device, running).await?;
        for (conversation, titles) in undone {
            let Some(talk) = self.books.talk(conversation).await? else { continue };
            let Some(place) = talk.shown.place_on(device) else { continue };
            let titles = titles.iter().map(|title| format!("- {title}")).collect::<Vec<_>>().join("\n");
            let text = format!(
                "“{}” is connected again. This was not done there, or it ended with the app:\n{titles}\nDo it now if it's \
                 still needed.",
                place.name
            );
            self.tell_about_a_computer(conversation, &text, true).await?;
        }
        Ok(())
    }

    /// Takes the result of something that a conversation went on without. False if it is not one of those.
    pub async fn came_late(
        self: &Arc<Self>,
        device: Uuid,
        call: Uuid,
        result: &ComputerResult,
    ) -> anyhow::Result<bool> {
        let Some((conversation, title)) = self.books.done_late(call, device).await? else { return Ok(false) };
        let talk = self.books.talk(conversation).await?;
        let name = talk.as_ref().and_then(|talk| talk.shown.place_on(device)).map_or("", |place| &place.name);
        let how = if result.failed { "It failed" } else { "It's done" };
        let text = format!("“{name}” is connected again, with the result of “{title}”. {how}:\n{}", result.output);
        self.tell_about_a_computer(conversation, &tools::cut(&text, LONGEST_NEWS), true).await?;
        Ok(true)
    }

    /// Takes the result of a call that a computer had to do.
    pub async fn computer_result(
        self: &Arc<Self>,
        device: Uuid,
        id: Uuid,
        result: ComputerResult,
    ) -> Result<(), ApiError> {
        if self.came_late(device, id, &result).await.map_err(ApiError::internal)? {
            return Ok(());
        }
        let is_for = |waits_for: Option<WaitsFor>| matches!(waits_for, Some(WaitsFor::Computer { device_id, .. }) if device_id == device);
        if !self.books.call(id).await?.is_some_and(|call| is_for(call.waits_for)) {
            return Err(ApiError::not_found());
        }
        let result = serde_json::to_value(result).map_err(ApiError::internal)?;
        let conversation = self.books.answer_call(id, &result).await?.ok_or_else(ApiError::not_found)?;
        self.nudge(conversation);
        Ok(())
    }

    /// Only a computer where a conversation works can say something about it.
    async fn works_on(&self, device: Uuid, conversation: Uuid) -> Result<Talk, ApiError> {
        let talk = self.books.talk(conversation).await?.ok_or_else(ApiError::not_found)?;
        if talk.shown.place_on(device).is_some() { Ok(talk) } else { Err(ApiError::not_found()) }
    }

    /// How a command is getting on. Only kept in memory, because what matters of it stands in the result.
    pub async fn computer_command(&self, device: Uuid, mut command: RunningCommand) -> Result<(), ApiError> {
        self.works_on(device, command.conversation).await?;
        command.printed = hidden::text(&command.printed);
        command.command = hidden::text(&command.command);
        command.device_id = device;
        self.command(command);
        Ok(())
    }

    /// Something happened on a computer that the AI should know.
    pub async fn computer_news(self: &Arc<Self>, device: Uuid, id: Uuid, news: ComputerNews) -> Result<(), ApiError> {
        let ComputerNews { mut text, now } = news;
        let talk = self.works_on(device, id).await?.shown;
        let is_main = talk.computer.as_ref().is_some_and(|main| main.device_id == device);
        if let Some(place) = talk.place_on(device).filter(|_| !is_main) {
            text = format!("On “{}”: {text}", place.name);
        }
        self.tell_about_a_computer(id, &text, now).await.map_err(ApiError::internal)
    }

    /// Something happened on a computer that the AI should know, right away or when it works the next time.
    pub async fn tell_about_a_computer(self: &Arc<Self>, talk: Uuid, news: &str, now: bool) -> anyhow::Result<()> {
        // Files on somebody's own computer are as private as it gets.
        let letter =
            NewLetter { quiet: !now, ..NewLetter::notice(Origin::Person, show::from_the_computer(news), true) };
        Books::post(&mut *self.books.pool.acquire().await?, talk, &letter).await?;
        self.nudge(talk);
        Ok(())
    }

    /// Whoever signs in again is somebody new to the hub, on a computer that it knows. The same goes for somebody who has
    /// the app and the helper on one computer. The projects and conversations with a folder there come along.
    async fn come_back(self: &Arc<Self>, device: Uuid, machine: &str, folders: &[String]) -> anyhow::Result<()> {
        if folders.is_empty() {
            return Ok(());
        }
        let all = self.reachable().await?.into_iter().map(|one| one.device);
        let Some(here) = all.into_iter().find(|one| one.id == device) else { return Ok(()) };
        let machines: Vec<(Uuid, Option<String>)> =
            sqlx::query_as("select device_id, about->>'machine' from computers").fetch_all(&self.books.pool).await?;
        let machines: HashMap<_, _> = machines
            .into_iter()
            .filter_map(|(id, machine)| Some((id, machine.filter(|one| !one.is_empty())?)))
            .collect();
        let moved = |was: Computer| {
            let is_here = match machines.get(&was.device_id).filter(|_| !machine.is_empty()) {
                Some(known) => known == machine,
                None => was.name == here.name && was.platform == here.platform,
            };
            let moves = is_here
                && folders.contains(&was.folder)
                && was.device_id != device
                && !self.is_connected(was.device_id);
            moves.then_some(Computer { device_id: device, ..was })
        };
        for project in self.projects().await? {
            if let Some(computer) = project.computer.and_then(moved) {
                let change = ProjectChange { computer: Some(computer), ..Default::default() };
                self.change_project(project.id, change, true).await?;
            }
            for was in project.also_on {
                let Some(place) = moved(was.clone()) else { continue };
                self.books.move_work(project.id, was.device_id, device).await?;
                for place in [Computer { folder: String::new(), ..was }, place] {
                    let change = ProjectChange { also_on: Some(place), ..Default::default() };
                    self.change_project(project.id, change, true).await?;
                }
            }
        }
        for (conversation, main, also_on) in self.books.workspaces().await? {
            let places = std::iter::once(&main).chain(&also_on);
            let left: Vec<_> = places.filter(|was| moved((*was).clone()).is_some()).map(|was| was.device_id).collect();
            if left.is_empty() {
                continue;
            }
            for was in left {
                self.books.move_work(conversation, was, device).await?;
            }
            let now = |was: Computer| moved(was.clone()).unwrap_or(was);
            let also_on: Vec<_> = also_on.into_iter().map(now).collect();
            self.places_are(conversation, Some(&now(main)), &also_on).await?;
        }
        Ok(())
    }

    /// Everybody calls a computer by the name that it has now, the AI as well.
    pub async fn names_of_computers(self: &Arc<Self>) -> anyhow::Result<()> {
        for Reachable { device: Device { id, name, .. }, .. } in self.reachable().await? {
            if self.books.call_computer(id, &name).await? {
                self.emit(AiEvent::Reload);
            }
        }
        Ok(())
    }

    /// What people hear about work that waits for a computer, with what helps.
    pub async fn why_away(&self, computer: Uuid) -> anyhow::Result<String> {
        let known = self.reachable().await?.into_iter().find(|one| one.device.id == computer);
        Ok(match known.map(|one| one.device) {
            Some(Device { name, kind: DeviceKind::Helper, .. }) => {
                format!("“{name}” is off or not connected. This continues when it's back")
            }
            Some(Device { name, .. }) => {
                format!("“{name}” is off, or the app isn't open there. This continues when it's back")
            }
            None => {
                "The computer for this is no longer signed in, or no longer shared with you. Choose another one".into()
            }
        })
    }

    /// Those that are on come first, and then those that were on last.
    pub async fn known_computers(&self) -> anyhow::Result<Vec<KnownComputer>> {
        let known: Vec<(Uuid, Json<AboutComputer>)> =
            sqlx::query_as("select device_id, about from computers").fetch_all(&self.books.pool).await?;
        let mut known: HashMap<_, _> = known.into_iter().map(|(id, about)| (id, about.0)).collect();
        // One that is not signed in any more is not theirs.
        let computers = self.reachable().await?.into_iter().filter_map(|Reachable { device, lent }| {
            let Device { id, name, platform, kind, last_seen_at, .. } = device;
            let is_helper = kind == DeviceKind::Helper;
            let (about, is_on) = (known.remove(&id)?, self.is_connected(id));
            let (lent_by, open_to) = (lent.map(|lent| lent.person), Audience::Private);
            let used_now = vec![];
            Some(KnownComputer {
                id,
                name,
                platform,
                is_helper,
                is_on,
                last_seen_at,
                about,
                lent_by,
                open_to,
                used_now,
            })
        });
        let mut computers: Vec<_> = computers.collect();
        // Several people may use one computer, each with an account of their own. Then nobody needs that of another one.
        let own: Vec<_> = computers.iter().filter(|one| one.is_on && one.lent_by.is_none()).cloned().collect();
        let is_theirs_too = |one: &KnownComputer| {
            !one.about.machine.is_empty() && own.iter().any(|own| own.about.machine == one.about.machine)
        };
        computers.retain(|one| one.lent_by.is_none() || !is_theirs_too(one));
        computers.sort_by_key(|computer| (!computer.is_on, std::cmp::Reverse(computer.last_seen_at)));
        Ok(computers)
    }

    /// Asks one of this person's computers for something, for them. Whether they may have it is up to that computer.
    pub async fn ask_computer(self: &Arc<Self>, computer: Uuid, ask: Ask) -> Result<Value, NotDone> {
        let known = self.reachable().await?.into_iter().find(|one| one.device.id == computer);
        let name = known.ok_or(NotDone::NoSuchComputer)?.device.name;
        if !self.is_connected(computer) {
            return Err(NotDone::IsOff(name));
        }
        // What is large takes its time.
        let longest = match &ask {
            Ask::Fetch { parcel, .. } | Ask::Send { parcel, .. } => LONGEST + self.computers.parcels.takes(*parcel),
            Ask::Compare { .. } => LONGEST_WITH_ALL_FILES,
            Ask::SendFiles { parcel, .. } | Ask::TakeFiles { parcel: Some(parcel), .. } => {
                LONGEST_WITH_ALL_FILES + self.computers.parcels.takes(*parcel)
            }
            _ => LONGEST,
        };
        match self.answer_of(computer, ask, longest).await {
            Some(Told::Well { answer }) => Ok(answer),
            Some(Told::Wrong { why }) => Err(NotDone::Wrong(why)),
            None => Err(NotDone::IsSilent(name)),
        }
    }

    async fn answer_of(self: &Arc<Self>, computer: Uuid, ask: Ask, longest: Duration) -> Option<Told> {
        let (id, (tell, told)) = (Uuid::now_v7(), oneshot::channel());
        self.computers.asked.lock().insert(id, (computer, tell));
        self.tell_computer(computer, &ComputerEvent::Ask { id, ask });
        let is_gone = async {
            loop {
                tokio::time::sleep(GONE_AFTER).await;
                if !self.is_connected(computer) && self.is_off_since(computer).is_ok() {
                    return;
                }
            }
        };
        let told = tokio::select! {
            told = tokio::time::timeout(longest, told) => told.ok().and_then(Result::ok),
            () = is_gone => None,
        };
        self.computers.asked.lock().remove(&id);
        told
    }

    /// Takes what a computer answers. False if nobody has asked it, or not any more.
    pub fn computer_told(&self, device: Uuid, id: Uuid, told: Told) -> bool {
        let mut asked = self.computers.asked.lock();
        if asked.get(&id).is_none_or(|(computer, _)| *computer != device) {
            return false;
        }
        asked.remove(&id).is_some_and(|(_, tell)| tell.send(told).is_ok())
    }

    /// Where the AI is going to work, after that computer has said that it may.
    pub async fn use_computer(self: &Arc<Self>, computer: Computer) -> Result<Computer, NotDone> {
        let Computer { device_id, folder, freedom, is_own, .. } = computer;
        let known = self.reachable().await?.into_iter().find(|one| one.device.id == device_id);
        let Device { name, platform, .. } = known.ok_or(NotDone::NoSuchComputer)?.device;
        let ask = Ask::UseFolder { folder: folder.clone(), freedom: Some(freedom) };
        let freedom: Freedom = understood(self.ask_computer(device_id, ask).await?)?;
        Ok(Computer { device_id, name, folder, platform, freedom, is_own })
    }

    /// What lies in a folder where a conversation works. None when the computer does not answer.
    pub async fn look_around(self: &Arc<Self>, conversation: Uuid, computer: &Computer) -> Option<Surroundings> {
        /// The person waits for the AI.
        const LONGEST: Duration = Duration::from_secs(5);
        if !self.is_connected(computer.device_id) {
            return None;
        }
        let ask = Ask::LookAround { conversation, folder: computer.folder.clone() };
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
        let mut lines = self.account.computers.lines.lock();
        let Some(mine) = lines.get_mut(&self.device) else { return };
        mine.retain(|line| line.id != self.line);
        if mine.is_empty() {
            lines.remove(&self.device);
            self.account.computers.left.lock().insert(self.device, Timestamp::now());
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(self.account.clone().computer_left(self.device));
            }
        }
    }
}
