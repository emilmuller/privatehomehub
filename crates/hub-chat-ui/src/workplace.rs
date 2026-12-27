//! The folder that the AI works in, for texts and buttons that lead to its files. The disk of this computer is always at
//! hand. What is on another one is asked for and remembered.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{App, Context, Entity};
use hub_app::keep;
use hub_client::protocol::ai::{Computer, computers::Ask};
use uuid::Uuid;

use crate::{assistant::Assistant, hands, this_computer};

#[derive(Debug, Clone, PartialEq)]
pub struct Workplace {
    pub computer: Uuid,
    pub folder: String,
    pub is_here: bool,
    /// Only for another computer, once it has said it.
    names: Option<Arc<Names>>,
}

#[derive(Debug, Default, PartialEq)]
struct Names {
    /// Those that were changed last first. Folders end with a slash.
    all: Arc<Vec<String>>,
    each: HashSet<String>,
}

/// What is known of the other computers.
#[derive(Default)]
pub struct Workplaces(HashMap<(Uuid, String), Known>);

#[derive(Default)]
struct Known {
    names: Option<Arc<Names>>,
    is_asked: bool,
    /// Something may have changed since it was asked.
    asks_again: bool,
}

impl Workplaces {
    /// Tells whoever observes it when something is known that was not known before.
    pub fn known(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            // A computer that was off can say it now.
            let assistant = Assistant::listening(cx);
            cx.observe(&assistant, |this: &mut Self, _, cx| {
                let missing = this.0.iter().filter(|(_, known)| known.names.is_none() && !known.is_asked);
                let missing: Vec<_> = missing.map(|(place, _)| place.clone()).collect();
                for (computer, folder) in missing {
                    if hands::is_on(computer, cx) {
                        this.look(computer, folder, cx);
                    }
                }
            })
            .detach();
            Self::default()
        })
    }

    fn look(&mut self, computer: Uuid, folder: String, cx: &mut Context<Self>) {
        let known = self.0.entry((computer, folder.clone())).or_default();
        if known.is_asked {
            known.asks_again = true;
            return;
        }
        (known.is_asked, known.asks_again) = (true, false);
        let names = hands::ask::<Vec<String>>(computer, Ask::Names { folder: folder.clone() }, cx);
        cx.spawn(async move |this, cx| {
            let names = names.await;
            this.update(cx, |this, cx| {
                let known = this.0.entry((computer, folder.clone())).or_default();
                known.is_asked = false;
                // Nobody asked to see this, so nobody has to hear that it did not work.
                if let Ok(all) = names {
                    let names = Names { each: all.iter().cloned().collect(), all: Arc::new(all) };
                    if known.names.as_deref() != Some(&names) {
                        known.names = Some(Arc::new(names));
                        cx.notify();
                    }
                }
                if known.asks_again {
                    this.look(computer, folder, cx);
                }
            })
        })
        .detach();
    }
}

impl Workplace {
    pub fn of(computer: &Computer, cx: &mut App) -> Self {
        let (id, folder) = (computer.device_id, computer.folder.clone());
        let is_here = hands::is_here(computer, cx);
        let mut names = None;
        if !is_here {
            let all = Workplaces::known(cx);
            match all.read(cx).0.get(&(id, folder.clone())) {
                Some(known) => names = known.names.clone(),
                None => all.update(cx, |all, cx| all.look(id, folder.clone(), cx)),
            }
        }
        Self { computer: id, folder, is_here, names }
    }

    /// Something in it may be different now.
    pub fn look_again(&self, cx: &mut App) {
        if !self.is_here {
            Workplaces::known(cx).update(cx, |all, cx| all.look(self.computer, self.folder.clone(), cx));
        }
    }

    /// Where something in it is, if it is on this computer.
    pub fn here(&self, path: &str) -> Option<PathBuf> {
        self.is_here.then(|| Path::new(&self.folder).join(path))
    }

    pub fn has_file(&self, path: &str) -> bool {
        match self.here(path) {
            Some(path) => path.is_file(),
            None => self.names.as_ref().is_some_and(|names| names.each.contains(path)),
        }
    }

    /// The same for folders, which end with a slash on other computers.
    pub fn has(&self, path: &str) -> bool {
        match self.here(path) {
            Some(there) => !path.contains("..") && there.exists(),
            None => self.has_file(path),
        }
    }

    /// Nothing as long as nobody knows.
    pub fn is_empty(&self) -> Option<bool> {
        match self.here("") {
            Some(folder) => Some(std::fs::read_dir(folder).is_ok_and(|mut files| files.next().is_none())),
            None => self.names.as_ref().map(|names| names.all.is_empty()),
        }
    }

    /// The files and folders in it, those that were changed last first. Takes a moment on this computer.
    pub fn names(&self) -> Arc<Vec<String>> {
        match self.here("") {
            Some(folder) => Arc::new(this_computer::names(&folder)),
            None => self.names.as_ref().map(|names| names.all.clone()).unwrap_or_default(),
        }
    }
}
