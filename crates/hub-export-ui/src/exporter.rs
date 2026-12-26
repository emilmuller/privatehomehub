//! The copy that is being made, whichever page people are on.

use std::{path::PathBuf, pin::pin, rc::Rc, sync::Arc, time::Duration};

use futures::Stream;
use gpui_kit::{App, Context, SharedString, Task, Window};
use hub_app::{
    Account, Doing, ask_folder, done_doing, failure, follow, go_to, keep, now_doing, open::safe_name, words,
};
use hub_client::{Error, Session, messenger::ChatView};
use hub_export::{Outcome, Part, Progress, Wanted, export, export_in_an_emergency};
use hub_messages_ui::all_chats;
use jiff::ZonedDateTime;
use tokio::sync::watch;
use uuid::Uuid;

use crate::EXPORT;

const DOING: &str = "export";

/// Nobody can read faster.
const TELL: Duration = Duration::from_millis(200);

pub enum Now {
    Nothing,
    Going(Option<Progress>),
    Done { outcome: Outcome, folder: PathBuf },
}

pub struct Exporter {
    pub now: Now,
    pub trouble: Option<SharedString>,
    /// Also what everyone at home shares.
    pub shared: bool,
    /// Dropping it stops the work.
    work: Option<Task<()>>,
}

/// What is copied.
enum What {
    /// Everything that belongs to whoever is signed in, with the messages that this device knows.
    Own { chats: Vec<Arc<ChatView>>, shared: bool },
    /// What is private to somebody who has chosen them for emergencies.
    InAnEmergency(Uuid),
}

enum Step {
    Now(Progress),
    Ended(Result<Outcome, Error>),
}

impl Exporter {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self { now: Now::Nothing, trouble: None, shared: false, work: None }
    }

    fn start_own(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        match all_chats(cx) {
            Some(chats) => self.start(What::Own { chats, shared: self.shared }, folder, cx),
            None => {
                self.trouble = Some("Your messages are still loading. Try again in a moment.".into());
                cx.notify();
            }
        }
    }

    fn start(&mut self, what: What, folder: PathBuf, cx: &mut Context<Self>) {
        self.trouble = None;
        self.tell(None, cx);
        let mut steps = follow(cx, steps(Account::session(cx), what, folder.clone()));
        self.work = Some(cx.spawn(async move |this, cx| {
            while let Some(step) = steps.recv().await {
                let told = this.update(cx, |this, cx| match step {
                    Step::Now(progress) => this.tell(Some(progress), cx),
                    Step::Ended(outcome) => this.ended(outcome, folder.clone(), cx),
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }

    fn ended(&mut self, outcome: Result<Outcome, Error>, folder: PathBuf, cx: &mut Context<Self>) {
        let done = outcome.as_ref().ok().map(|outcome| ("Export complete".into(), saved(outcome).into()));
        done_doing(DOING, done, cx);
        self.now = match outcome {
            Ok(outcome) => Now::Done { outcome, folder },
            Err(error) => {
                self.trouble = Some(failure(&error, cx));
                Now::Nothing
            }
        };
        cx.notify();
    }

    fn tell(&mut self, progress: Option<Progress>, cx: &mut Context<Self>) {
        let doing = Doing {
            id: DOING,
            name: EXPORT.name.into(),
            words: how_far(progress).into(),
            share: progress.and_then(share),
            place: EXPORT.id,
            open: Rc::new(|cx| go_to(EXPORT.id, cx)),
        };
        now_doing(doing, cx);
        self.now = Now::Going(progress);
        cx.notify();
    }

    /// What was copied stays, and the next try goes on from there.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.work = None;
        self.trouble = None;
        done_doing(DOING, None, cx);
        self.now = Now::Nothing;
        cx.notify();
    }
}

/// Asks where to, and begins.
pub fn ask(window: &Window, cx: &mut App) {
    ask_where("Private Home Hub", window, cx, |exporter, folder, cx| exporter.start_own(folder, cx));
}

/// The same for what is private to somebody who has chosen whoever is signed in for emergencies.
pub fn ask_for(person: Uuid, name: SharedString, window: &Window, cx: &mut App) {
    ask_where(&name, window, cx, move |exporter, folder, cx| {
        exporter.start(What::InAnEmergency(person), folder, cx);
        go_to(EXPORT.id, cx);
    });
}

/// The copy gets a folder of its own, the same one all day, so that another try goes on with it.
fn ask_where(
    name: &str,
    window: &Window,
    cx: &mut App,
    start: impl FnOnce(&mut Exporter, PathBuf, &mut Context<Exporter>) + 'static,
) {
    let asked = ask_folder("Choose where to save the copy", window);
    let exporter = keep(cx, Exporter::new);
    let name = format!("{} {}", safe_name(name), ZonedDateTime::now().strftime("%Y-%m-%d"));
    cx.spawn(async move |cx| {
        if let Some(folder) = asked.await {
            exporter.update(cx, |exporter, cx| start(exporter, folder.join(name), cx));
        }
    })
    .detach();
}

/// Runs for as long as somebody reads it.
fn steps(session: Session, what: What, folder: PathBuf) -> impl Stream<Item = Step> + Send {
    async_stream::stream! {
        let (say, mut progress) = watch::channel(None);
        let mut tick = tokio::time::interval(TELL);
        let tell = move |now| _ = say.send_replace(Some(now));
        let mut run = pin!(async move {
            match what {
                What::Own { chats, shared } => export(&session, &chats, &Wanted { folder, shared }, tell).await,
                What::InAnEmergency(person) => export_in_an_emergency(&session, person, folder, tell).await,
            }
        });
        loop {
            tokio::select! {
                outcome = &mut run => {
                    yield Step::Ended(outcome);
                    return;
                }
                _ = tick.tick() => {}
            }
            let news = progress.has_changed().unwrap_or(false);
            let now = *progress.borrow_and_update();
            if let Some(now) = now.filter(|_| news) {
                yield Step::Now(now);
            }
        }
    }
}

/// Files take the most time by far, so only they count.
pub fn share(progress: Progress) -> Option<f32> {
    (progress.part == Part::Files && progress.all > 0).then(|| (progress.done as f64 / progress.all as f64) as f32)
}

pub fn how_far(progress: Option<Progress>) -> String {
    let Some(progress) = progress else { return "Starting".into() };
    match progress.part {
        Part::Calendars => "Saving calendars".into(),
        Part::Data => "Saving lists, projects and other data".into(),
        Part::Posts => "Saving posts".into(),
        Part::Wiki => "Saving the wiki".into(),
        Part::Assistant => "Saving chats with the assistant".into(),
        Part::Messages => "Saving messages".into(),
        Part::Files => format!("{} remaining", words::size(progress.all.saturating_sub(progress.done) as i64)),
    }
}

pub fn saved(outcome: &Outcome) -> String {
    format!("{} saved", words::many(outcome.files, "file", "files"))
}
