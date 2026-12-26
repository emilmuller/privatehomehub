//! What goes on with the files somebody chose, whichever page they are on.

use std::{collections::HashSet, path::PathBuf, rc::Rc, sync::Arc};

use futures::FutureExt;
use gpui_kit::{App, Context, SharedString, Task, Window};
use hub_app::{
    Account, Doing, Step, ask_files, ask_folders, done_doing, failure, folder, follow_work, go_to, keep, now_doing,
    online,
};
use hub_import::{Choices, Found, Hints, Import, Outcome, Progress, Unfinished, give_up, look, unfinished};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::BRING;

const DOING: &str = "import";

pub enum Now {
    Nothing,
    /// It reads what somebody chose.
    Looking,
    /// It knows what there is, and waits for a yes.
    Found {
        found: Found,
        choices: Choices,
        albums: usize,
    },
    Going(Progress),
    Done {
        outcome: Outcome,
        photos: Arc<HashSet<Uuid>>,
    },
    /// The app was closed in the middle, and what was chosen is not there any more.
    Lost(Vec<PathBuf>),
}

pub struct Importer {
    pub now: Now,
    pub trouble: Option<SharedString>,
    /// Dropping it stops the work.
    work: Option<Task<()>>,
}

impl Importer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self { now: Now::Nothing, trouble: None, work: None };
        if let Some(Unfinished { paths, choices }) = place(cx).and_then(|folder| unfinished(&folder)) {
            this.look(paths, choices, true, cx);
        }
        this
    }

    /// Whether files can be chosen now.
    pub fn is_open(&self) -> bool {
        !matches!(self.now, Now::Looking | Now::Going(_))
    }

    /// Looks at files and folders, together with those that wait for a yes already.
    pub fn add(&mut self, mut paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !self.is_open() || paths.is_empty() {
            return;
        }
        let mut before = Choices::default();
        if let Now::Found { found, choices, .. } = &self.now {
            paths.splice(0..0, found.paths.iter().cloned());
            // What somebody decided about the first ones still counts.
            before = choices.clone();
        }
        let mut seen = std::collections::HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        self.look(paths, before, false, cx);
    }

    /// `goes_on` when somebody said yes to it before.
    fn look(&mut self, paths: Vec<PathBuf>, choices: Choices, goes_on: bool, cx: &mut Context<Self>) {
        self.now = Now::Looking;
        self.trouble = None;
        let hints = hints(cx);
        let chosen = paths.clone();
        let found = online(cx, async move { tokio::task::spawn_blocking(move || look(paths, &hints)).await });
        self.work = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                match found {
                    Err(crashed) => {
                        tracing::error!(%crashed, "files could not be looked at");
                        this.now = Now::Nothing;
                        this.trouble =
                            Some("Some of these files couldn't be read. Try importing them one at a time.".into());
                    }
                    Ok(found) if goes_on && found.things.is_empty() => this.now = Now::Lost(chosen),
                    Ok(found) if goes_on => this.go(found, choices, cx),
                    Ok(found) => {
                        let albums = found.things.albums().len();
                        this.now = Now::Found { found, choices, albums };
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn choose(&mut self, change: impl FnOnce(&mut Choices), cx: &mut Context<Self>) {
        if let Now::Found { choices, .. } = &mut self.now {
            change(choices);
            cx.notify();
        }
    }

    /// Brings what was found.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.now, Now::Nothing) {
            Now::Found { found, choices, .. } => self.go(found, choices, cx),
            other => self.now = other,
        }
    }

    fn go(&mut self, found: Found, choices: Choices, cx: &mut Context<Self>) {
        cx.notify();
        let import = place(cx)
            .ok_or_else(|| std::io::Error::other("this user has no folder for app data"))
            .and_then(|folder| Import::new(Account::session(cx), found, choices, &folder));
        let import = match import {
            Ok(import) => import,
            Err(error) => {
                tracing::error!(%error, "an import cannot begin");
                self.now = Now::Nothing;
                self.trouble =
                    Some("Couldn't save the import progress. Check that this computer has enough free space.".into());
                return;
            }
        };
        self.tell(import.progress().borrow().clone(), cx);
        let progress = import.progress();
        let work = async move { import.run().await.map(|outcome| (outcome, import.photos())) };
        let mut steps = follow_work(cx, progress, work);
        self.work = Some(cx.spawn(async move |this, cx| {
            while let Some(step) = steps.recv().await {
                let told = this.update(cx, |this, cx| {
                    match step {
                        Step::Now(progress) => this.tell(progress, cx),
                        Step::Ended(Ok((outcome, photos))) => {
                            let words = outcome.in_words().into();
                            done_doing(DOING, Some(("Import complete".into(), words)), cx);
                            this.now = Now::Done { outcome, photos: Arc::new(photos) };
                        }
                        Step::Ended(Err(error)) => {
                            done_doing(DOING, None, cx);
                            this.now = Now::Nothing;
                            this.trouble = Some(failure(&error, cx));
                        }
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }

    fn tell(&mut self, progress: Progress, cx: &mut Context<Self>) {
        let doing = Doing {
            id: DOING,
            name: BRING.name.into(),
            words: progress.in_words().into(),
            share: Some(progress.share()),
            place: BRING.id,
            open: Rc::new(|cx| go_to(BRING.id, cx)),
        };
        now_doing(doing, cx);
        self.now = Now::Going(progress);
    }

    /// Ends it, or puts away what was found. What has arrived stays.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.work = None;
        self.trouble = None;
        done_doing(DOING, None, cx);
        if matches!(self.now, Now::Going(_) | Now::Lost(_))
            && let Some(folder) = place(cx)
            && let Err(error) = give_up(&folder)
        {
            tracing::warn!(%error, "a stopped import would begin again");
        }
        self.now = Now::Nothing;
        cx.notify();
    }
}

/// Where this computer remembers how far it came. Every person on every hub has their own.
fn place(cx: &App) -> Option<PathBuf> {
    let Account { session, me } = cx.global::<Account>();
    Some(folder()?.join("import").join(session.hub().key().to_string()).join(me.user_id.to_string()))
}

fn hints(cx: &App) -> Hints {
    let me = &cx.global::<Account>().me;
    let place = sys_locale::get_locale().unwrap_or_default().replace('_', "-");
    // The only ones who write the month first and also use these apps in numbers.
    let month_first = ["-US", "-PH"].iter().any(|country| place.ends_with(country));
    Hints { names: vec![me.person.name.clone(), me.username.clone()], today: ZonedDateTime::now().date(), month_first }
}

/// Asks for files, or for folders, and looks at them.
pub fn ask(folders: bool, window: &Window, cx: &mut App) {
    let title = "Choose what to import";
    let asked = match folders {
        true => ask_folders(title, window).boxed_local(),
        false => ask_files(title, None, window).boxed_local(),
    };
    let importer = keep(cx, Importer::new);
    cx.spawn(async move |cx| {
        let paths = asked.await;
        if !paths.is_empty() {
            importer.update(cx, |importer, cx| importer.add(paths, cx));
        }
    })
    .detach();
}
