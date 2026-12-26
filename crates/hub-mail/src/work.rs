//! One task for each mailbox stays connected to its service, for as long as the hub runs.

use std::{
    collections::BTreeSet,
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use async_imap::extensions::idle::IdleResponse;
use futures::FutureExt;
use hub_accounts::Account;
use hub_live::Changed;
use hub_protocol::{
    contacts::{CONTACTS, KNOWN},
    homes::PEOPLE,
    mail::{DRAFTS, DraftState, FolderRole, MAIL, MailboxState},
};
use jiff::Timestamp;
use tokio::{
    sync::Notify,
    task::{AbortHandle, JoinSet},
};
use uuid::Uuid;

use crate::{
    Mail, MailError, Result,
    drafts::Tries,
    lock,
    server::{PATIENCE, Trouble},
    store::{FolderRow, Store},
    sync::{Looked, Stopped, Visit},
};

/// How long to listen for new mail before looking at all folders again. Services hang up after half an hour of silence,
/// and home routers forget silent connections much sooner.
const LISTEN: Duration = Duration::from_secs(5 * 60);
/// How often to look at a service that does not say when something comes.
const ROUND: Duration = Duration::from_secs(60);
/// After something went wrong, the time doubles from the first to the second.
const FIRST_WAIT: Duration = Duration::from_secs(5);
const LONGEST_WAIT: Duration = Duration::from_secs(10 * 60);
/// Trying a wrong password again and again locks people out of their accounts.
const LOCKED_OUT: Duration = Duration::from_secs(12 * 60 * 60);
/// Every how many rounds everything is compared where the service does not count changes.
const CLOSELY: u32 = 12;
/// While somebody has their drafts open, the hub looks for what another program did with them after this long.
const FRESH: Duration = Duration::from_secs(5);

pub enum Job {
    /// Stay connected to a mailbox.
    Keep(Uuid, Uuid),
    /// Send a draft of a person at some moment.
    Send(Uuid, Uuid, Timestamp),
    /// Bring back what a person has snoozed until then, or wants an answer to by then.
    BringBack(Uuid, Timestamp),
}

/// Waits until some moment. The clock of the computer can change meanwhile, for example because it slept.
pub async fn until(at: Timestamp) {
    const LONGEST: Duration = Duration::from_secs(60);
    while let Ok(left) = Duration::try_from(at.duration_since(Timestamp::now())).map(|left| left.min(LONGEST))
        && !left.is_zero()
    {
        tokio::time::sleep(left).await;
    }
}

/// What the rest of the hub sees of the task for a mailbox. The task ends with it.
pub struct Worker {
    user: Uuid,
    signals: Arc<Signals>,
    task: AbortHandle,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Worker {
    pub fn state(&self) -> MailboxState {
        lock(&self.signals.state).clone()
    }
}

fn users_of(accounts: &[Account]) -> BTreeSet<Uuid> {
    accounts.iter().map(|account| account.user).collect()
}

struct Signals {
    state: std::sync::Mutex<MailboxState>,
    /// Somebody did something here that the service should know.
    errand: Notify,
    /// Somebody wants it to try again now.
    again: Notify,
    /// Somebody changed a draft, or looks at them.
    drafts: Notify,
    looks_at_drafts: AtomicBool,
}

impl Mail {
    /// Has everything up to date, for as long as the hub runs.
    pub async fn work(self) {
        self.begin(self.accounts().all().unwrap_or_default()).await;
        tokio::join!(
            self.keep_all(),
            self.keep_sorting(),
            self.keep_knowing(),
            self.keep_looking_back(),
            self.keep_agreeing()
        );
    }

    /// Whom somebody knows decides which mail is doubtful, so it is looked at again when that changes.
    async fn keep_knowing(&self) {
        let mut news = self.0.setup.live.listen_for_all();
        while let Some(changed) = news.next().await {
            let is_about_people = match changed {
                Changed::Everything => true,
                Changed::Topics(topics) => [CONTACTS, KNOWN, PEOPLE].iter().any(|topic| topics.contains(*topic)),
            };
            if is_about_people {
                self.everybody().into_iter().for_each(|user| self.sort_soon(user));
            }
        }
    }

    /// All those who have a mailbox here.
    pub(crate) fn everybody(&self) -> BTreeSet<Uuid> {
        users_of(&self.accounts().all().unwrap_or_default())
    }

    async fn begin(&self, mut accounts: Vec<Account>) {
        accounts.retain(|account| crate::servers_of(account).is_some());
        for account in &accounts {
            let _ = self.0.jobs.send(Job::Keep(account.user, account.id));
        }
        for user in users_of(&accounts) {
            self.bring_back(user).await;
            self.sort_soon(user);
            if let Err(error) = self.go_on_sending(user).await {
                tracing::error!("Mail that should have been sent has to wait: {error}");
            }
        }
    }

    /// Leaves the mailboxes of somebody alone, because their account here was removed. Other connections with the same
    /// services rest as well, such as calendars.
    pub fn let_go(&self, user: Uuid) {
        self.accounts().set_resting(user, true);
        let theirs = self.accounts().of(user).unwrap_or_default();
        let mut workers = lock(&self.0.workers);
        theirs.iter().for_each(|account| drop(workers.remove(&account.id)));
    }

    /// Deletes everything of these mailboxes from the hub, passwords included. They stay as they are at their services.
    pub async fn forget(&self, user: Uuid) -> Result<()> {
        self.let_go(user);
        self.0.stores.remove(user).await?;
        Ok(self.accounts().forget(user)?)
    }

    /// Goes on for somebody whose account was restored.
    pub async fn take_up(&self, user: Uuid) {
        self.accounts().set_resting(user, false);
        self.begin(self.accounts().of(user).unwrap_or_default()).await;
    }

    async fn keep_all(&self) {
        let mut jobs = self.0.waiting.lock().await;
        let mut working = JoinSet::new();
        while let Some(job) = jobs.recv().await {
            while working.try_join_next().is_some() {}
            match job {
                Job::Keep(user, mailbox) => {
                    let signals = Arc::new(Signals {
                        state: MailboxState::Fetching { done: 0, all: 0 }.into(),
                        errand: Notify::new(),
                        again: Notify::new(),
                        drafts: Notify::new(),
                        looks_at_drafts: AtomicBool::new(false),
                    });
                    let task = working.spawn(self.clone().keep_up(user, mailbox, signals.clone()));
                    lock(&self.0.workers).insert(mailbox, Worker { user, signals, task });
                }
                Job::Send(user, draft, at) => {
                    let mail = self.clone();
                    working.spawn(async move {
                        until(at).await;
                        if let Err(error) = mail.deliver(user, draft).await {
                            tracing::error!("A mail could not be sent: {error}");
                        }
                        mail.drafts_changed(user);
                    });
                }
                Job::BringBack(user, at) => {
                    let mail = self.clone();
                    working.spawn(async move {
                        until(at).await;
                        mail.bring_back(user).await;
                    });
                }
            }
        }
    }

    /// Mails that waited when the hub was stopped go out now. Of those that were on their way, nobody knows.
    async fn go_on_sending(&self, user: Uuid) -> Result<()> {
        let store = self.store(user).await?;
        store.let_drafts_go().await?;
        for draft in store.drafts().await? {
            match draft.state {
                DraftState::Waiting { until, .. } if self.0.setup.era.has_lost(until) => {
                    let reason = "The hub was restored from an older backup and may have sent this before. Check your \
                                  Sent folder to see if it was sent";
                    let failed = DraftState::Failed { reason: reason.into() };
                    store.set_draft_state(draft.id, &["waiting"], &failed).await?;
                }
                DraftState::Waiting { until, .. } => self.send_later(user, draft.id, until),
                DraftState::Sending => {
                    let reason =
                        "The hub was turned off while sending this. Check your Sent folder to see if it was sent";
                    let failed = DraftState::Failed { reason: reason.into() };
                    store.set_draft_state(draft.id, &["sending"], &failed).await?;
                }
                DraftState::Writing | DraftState::Failed { .. } => {}
            }
        }
        Ok(())
    }

    pub(crate) fn send_later(&self, user: Uuid, draft: Uuid, at: Timestamp) {
        // The receiver lives as long as this does.
        let _ = self.0.jobs.send(Job::Send(user, draft, at));
    }

    pub(crate) fn wake_at(&self, user: Uuid, at: Timestamp) {
        let _ = self.0.jobs.send(Job::BringBack(user, at));
    }

    /// Something was done here.
    pub(crate) fn wake(&self, mailboxes: &[Uuid]) {
        let workers = lock(&self.0.workers);
        mailboxes.iter().filter_map(|id| workers.get(id)).for_each(|worker| worker.signals.errand.notify_one());
    }

    /// Somebody changed their drafts here, and the services should have them like that.
    pub(crate) fn drafts_changed(&self, user: Uuid) {
        self.tell(user, DRAFTS);
        self.signal_drafts(user, false);
    }

    /// Somebody looks at their drafts, so they should be up to date.
    pub(crate) fn looks_at_drafts(&self, user: Uuid) {
        self.signal_drafts(user, true);
    }

    fn signal_drafts(&self, user: Uuid, looks: bool) {
        for worker in lock(&self.0.workers).values().filter(|worker| worker.user == user) {
            worker.signals.looks_at_drafts.fetch_or(looks, Ordering::Relaxed);
            worker.signals.drafts.notify_one();
        }
    }

    /// Waits until there is something to do about the drafts of a mailbox.
    async fn until_drafts(&self, store: &Store, mailbox: Uuid, signals: &Signals, tries: &Tries, looked: Instant) {
        loop {
            if looked.elapsed() >= FRESH && signals.looks_at_drafts.swap(false, Ordering::Relaxed) {
                return;
            }
            let due = self.drafts_due(store, mailbox, tries).await.unwrap_or_else(|error| {
                tracing::error!("The hub does not know which drafts have to go to a service: {error}");
                None
            });
            let wait = match due {
                Some(due) => tokio::time::sleep(Duration::from_secs_f64(due)),
                None => tokio::time::sleep(LISTEN),
            };
            tokio::select! {
                () = signals.drafts.notified() => {}
                () = wait => if due.is_some() { return },
            }
        }
    }

    /// Tries a mailbox again right away, or for the first time.
    pub(crate) fn start_over(&self, user: Uuid, mailbox: Uuid) {
        let workers = lock(&self.0.workers);
        match workers.get(&mailbox).filter(|worker| !worker.task.is_finished()) {
            Some(worker) => {
                worker.signals.again.notify_one();
                worker.signals.errand.notify_one();
            }
            None => {
                let _ = self.0.jobs.send(Job::Keep(user, mailbox));
            }
        }
    }

    fn set_state(&self, user: Uuid, signals: &Signals, state: MailboxState) {
        let before = std::mem::replace(&mut *lock(&signals.state), state.clone());
        if before == state {
            return;
        }
        self.tell(user, MAIL);
        // How far it is with something is no news to anybody else.
        if !matches!((before, state), (MailboxState::Fetching { .. }, MailboxState::Fetching { .. })) {
            hub_accounts::tell(&self.0.setup.live, user);
        }
    }

    async fn keep_up(self, user: Uuid, mailbox: Uuid, signals: Arc<Signals>) {
        let mut failures = 0;
        let mut tries = Tries::default();
        loop {
            let stay = self.stay(user, mailbox, &signals, &mut failures, &mut tries);
            let stays = AssertUnwindSafe(stay).catch_unwind().await;
            let Err(stopped) = stays.unwrap_or_else(|_| Err(Stopped::Here(MailError::Invalid("it crashed".into()))))
            else {
                return;
            };
            let (reason, wait) = match stopped {
                Stopped::Here(MailError::NotFound | MailError::Accounts(hub_accounts::Error::NotFound)) => return,
                Stopped::There(trouble @ (Trouble::Wrong | Trouble::SignIn(_))) => {
                    let reason = trouble.to_string();
                    self.set_state(user, &signals, MailboxState::SignIn { reason: reason.clone() });
                    (Some(reason), LOCKED_OUT)
                }
                other => {
                    tracing::info!("A mailbox is not up to date: {other}");
                    let reason = match other {
                        Stopped::There(trouble) => trouble.to_string(),
                        Stopped::Here(_) => "Something went wrong in the hub".into(),
                    };
                    failures += 1;
                    // Connections break all the time, and nobody has to know.
                    let reason = (failures > 2).then_some(reason);
                    if let Some(reason) = reason.clone() {
                        self.set_state(user, &signals, MailboxState::Trouble { reason });
                    }
                    (reason, (FIRST_WAIT * 2u32.pow((failures - 1).min(10))).min(LONGEST_WAIT))
                }
            };
            if let (Some(reason), Ok(account)) = (reason, self.accounts().get(user, mailbox)) {
                self.cannot_fetch(&account, &reason, Timestamp::now() + wait).await;
            }
            tokio::select! {
                () = signals.again.notified() => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// Stays at the service until something goes wrong.
    async fn stay(
        &self,
        user: Uuid,
        mailbox: Uuid,
        signals: &Signals,
        failures: &mut u32,
        tries: &mut Tries,
    ) -> Result<(), Stopped> {
        let store = self.store(user).await?;
        let row = store.mailbox(mailbox).await?;
        let account = self.accounts().get(user, mailbox).map_err(MailError::from)?;
        let mut visit = self.visit(user, store.clone(), row.clone()).await?;
        let mut folders = visit.learn_folders().await?;
        self.tell(user, MAIL);
        // What is there but not here yet, for each folder.
        let mut missing = vec![0; folders.len()];
        let mut all = 0;
        for (folder, missing) in folders.iter().zip(&mut missing).filter(|(folder, _)| folder.next_uid.is_none()) {
            let here = store.copies(folder.id).await?.len();
            let there = visit.count(folder).await?;
            (*missing, all) = (there.saturating_sub(here), all + there);
        }

        let mut drafts_looked = Instant::now();
        let mut is_new = folders.iter().any(|folder| folder.next_uid.is_none());
        let mut round = 0;
        let mut looks_at_all = true;
        let mut looks_at_drafts = true;
        loop {
            let mut index = 0;
            while index < folders.len() {
                if visit.run_errands().await? {
                    looks_at_all = true;
                    index = 0;
                }
                let folder = &mut folders[index];
                let is_inbox = folder.role() == Some(FolderRole::Inbox);
                if !looks_at_all && !is_inbox {
                    index += 1;
                    continue;
                }
                let looked = visit.look(folder, is_inbox || round % CLOSELY == 0).await?;
                match std::mem::take(&mut visit.fetched) {
                    0 => {}
                    new => self.has_fetched(&account, &row, new, visit.can.idle),
                }
                match looked {
                    Looked::Same { nothing_new } => {
                        missing[index] = 0;
                        index += 1;
                        if !nothing_new {
                            self.tell(user, MAIL);
                            if is_inbox {
                                self.sort_soon(user);
                            }
                        }
                    }
                    Looked::More { left } => {
                        missing[index] = left;
                        let left: usize = missing.iter().sum();
                        all = all.max(left);
                        let state = MailboxState::Fetching { done: (all - left) as u32, all: all as u32 };
                        self.set_state(user, signals, state);
                        self.tell(user, MAIL);
                        if is_inbox {
                            self.sort_soon(user);
                        }
                    }
                    Looked::Interrupted => {}
                }
            }
            // What another program took out of one folder may be in another one now, so all of them are looked at before it
            // counts as deleted.
            match looks_at_all {
                true => store.let_go(mailbox).await?,
                false if store.has_lost(mailbox).await? => {
                    looks_at_all = true;
                    continue;
                }
                false => {}
            }
            if looks_at_all || looks_at_drafts {
                // What they answer has to be here first.
                self.sync_drafts(user, &mut visit, tries).await?;
                drafts_looked = Instant::now();
            }
            *failures = 0;
            self.set_state(user, signals, MailboxState::Current);
            if looks_at_all {
                self.has_fetched(&account, &row, 0, visit.can.idle);
            }
            if std::mem::take(&mut is_new) {
                // Only now the hub knows whom the person has mail with.
                self.sort_soon(user);
            }

            // While there is nothing else to do.
            if let Some(is_other) = visit.read_again(&folders).await? {
                if is_other {
                    self.tell(user, MAIL);
                }
                (looks_at_all, looks_at_drafts) = (false, false);
                continue;
            }

            let inbox = folders.iter().find(|folder| folder.role() == Some(FolderRole::Inbox)).cloned();
            let drafts = self.until_drafts(&store, mailbox, signals, tries, drafts_looked);
            let (back, news) = visit.wait(inbox, &signals.errand, drafts).await?;
            visit = back;
            looks_at_all = matches!(news, News::FromHere | News::Nothing);
            looks_at_drafts = news == News::Drafts;
            if news == News::Nothing {
                round += 1;
                let before = folders;
                folders = visit.learn_folders().await?;
                missing = vec![0; folders.len()];
                if before.iter().map(|folder| folder.id).ne(folders.iter().map(|folder| folder.id)) {
                    self.tell(user, MAIL);
                }
            }
        }
    }
}

/// Why a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    InInbox,
    FromHere,
    /// The drafts are not the same here and there.
    Drafts,
    /// It is just time to look again.
    Nothing,
}

impl Visit {
    /// How many mails are in a folder.
    async fn count(&mut self, folder: &FolderRow) -> Result<usize, Stopped> {
        let Some(path) = &folder.path else { return Ok(0) };
        let said = tokio::time::timeout(PATIENCE, self.room.status(path, "(MESSAGES)")).await??;
        Ok(said.exists as usize)
    }

    /// Waits until something comes, or somebody does something here.
    async fn wait(
        mut self,
        inbox: Option<FolderRow>,
        errand: &Notify,
        drafts: impl Future<Output = ()>,
    ) -> Result<(Self, News), Stopped> {
        if let Some(inbox) = &inbox
            && self.has_changed(inbox).await?
        {
            return Ok((self, News::InInbox));
        }
        if !self.can.idle || inbox.is_none() {
            let news = tokio::select! {
                () = errand.notified() => News::FromHere,
                () = drafts => News::Drafts,
                () = tokio::time::sleep(ROUND) => News::Nothing,
            };
            return Ok((self, news));
        }
        let Self { room, store, mailbox, can, open, fetched } = self;
        let mut idle = room.idle();
        tokio::time::timeout(PATIENCE, idle.init()).await??;
        let news = {
            let (heard, stop) = idle.wait_with_timeout(LISTEN);
            let mut heard = std::pin::pin!(heard);
            tokio::select! {
                heard = &mut heard => match heard? {
                    IdleResponse::NewData(_) => News::InInbox,
                    IdleResponse::Timeout | IdleResponse::ManualInterrupt => News::Nothing,
                },
                () = errand.notified() => {
                    drop(stop);
                    News::FromHere
                }
                () = drafts => {
                    drop(stop);
                    News::Drafts
                }
            }
        };
        let room = tokio::time::timeout(PATIENCE, idle.done()).await??;
        Ok((Self { room, store, mailbox, can, open, fetched }, news))
    }
}
