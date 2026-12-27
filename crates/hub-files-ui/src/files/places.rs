//! Where somebody can be in the files, and all folders that lead there.

use std::ops::{Deref, DerefMut};

use gpui_kit::{App, Context, Entity, Task};
use hub_app::{Account, Circles, HomePeople, Turns, audiences, keep, on_change, online, seen_by, seen_by_icon};
use hub_ui::Icon;
use hub_views::files::places::{Folders, Where};

/// For the tab of a place, and in front of its path.
pub fn icon(place: &Where) -> Icon {
    match place {
        Where::Top(space) => seen_by_icon(*space),
        Where::Recent => Icon::Clock,
        Where::Trash => Icon::Delete,
        Where::Found(_) => Icon::Search,
        Where::Folder(_) => Icon::Folder,
    }
}

/// All folders there are. Every window shares them, so that the tree and the path are there at once.
#[derive(Default)]
pub struct AllFolders {
    folders: Folders,
    /// The hub has said once what there is.
    pub is_ready: bool,
}

impl Deref for AllFolders {
    type Target = Folders;

    fn deref(&self) -> &Folders {
        &self.folders
    }
}

impl DerefMut for AllFolders {
    fn deref_mut(&mut self) -> &mut Folders {
        &mut self.folders
    }
}

impl AllFolders {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let mut this = Self::default();
            this.name_tops(cx);
            cx.observe_global::<Circles>(Self::name_tops).detach();
            cx.observe_global::<HomePeople>(Self::name_tops).detach();
            let turns = Turns::new(Self::fetch);
            turns.take(cx);
            on_change(cx, &["files"], move |_, cx| turns.take(cx));
            this
        })
    }

    /// What a place is called. Nothing as long as the hub hasn't said it.
    pub fn name(&self, place: &Where) -> String {
        let is_known = match place {
            Where::Folder(id) => self.is_ready || self.folders.get(*id).is_some(),
            _ => true,
        };
        if is_known { self.folders.name(place) } else { String::new() }
    }

    fn name_tops(&mut self, cx: &mut Context<Self>) {
        let named = audiences(cx).into_iter().map(|space| (space, seen_by(space, cx).to_string()));
        self.folders.name_tops(named.collect());
        cx.notify();
    }

    fn fetch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.folders().await });
        cx.spawn(async move |this, cx| {
            if let Ok(all) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.folders.set(all);
                    this.is_ready = true;
                    cx.notify();
                });
            }
        })
    }
}
