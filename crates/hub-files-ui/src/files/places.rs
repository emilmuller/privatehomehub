//! Where somebody can be in the files, and the tree of all folders that leads there.

use std::collections::HashMap;

use gpui_kit::{App, Context, Entity, SharedString};
use hub_app::{Account, Circles, HomePeople, audiences, keep, on_change, online, seen_by, seen_by_icon};
use hub_client::protocol::{Audience, File, FileKind, FolderPlace};
use hub_ui::Icon;
use hub_views::file_order::natural;
use uuid::Uuid;

use crate::uploads::Target;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Where {
    /// What is in no folder.
    Top(Audience),
    Folder(Uuid),
    /// What came last, wherever it is.
    Recent,
    Trash,
    Found(String),
}

const TOP: &str = "in-";

impl Where {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "recent" => Some(Self::Recent),
            "trash" => Some(Self::Trash),
            _ => match key.strip_prefix(TOP) {
                Some(space) => space.parse().ok().map(Self::Top),
                None => key.parse().ok().map(Self::Folder),
            },
        }
    }

    /// To remember it by, also after the app was closed.
    pub fn key(&self) -> String {
        match self {
            Self::Top(space) => format!("{TOP}{space}"),
            Self::Folder(id) => id.to_string(),
            Self::Recent => "recent".into(),
            Self::Trash => "trash".into(),
            Self::Found(_) => "found".into(),
        }
    }

    /// For its tab, and in front of its path.
    pub fn icon(&self) -> Icon {
        match self {
            Self::Top(space) => seen_by_icon(*space),
            Self::Recent => Icon::Clock,
            Self::Trash => Icon::Delete,
            Self::Found(_) => Icon::Search,
            Self::Folder(_) => Icon::Folder,
        }
    }

    /// Whether things from many folders are here together.
    pub fn is_mixed(&self) -> bool {
        matches!(self, Self::Recent | Self::Trash | Self::Found(_))
    }

    pub fn of(space: Audience, folder: Option<Uuid>) -> Self {
        folder.map_or(Self::Top(space), Self::Folder)
    }

    /// Where a file is. For something in a document, where the document is.
    pub fn around(file: &File) -> Self {
        Self::of(file.space, file.within.as_ref().map_or(file.parent, |within| within.folder))
    }
}

/// All folders there are. Every window shares them, so that the tree and the path are there at once.
#[derive(Default)]
pub struct Folders {
    /// Who this person shares files with, by the names that the folders at the top have.
    tops: Vec<(Audience, SharedString)>,
    all: HashMap<Uuid, FolderPlace>,
    inside: HashMap<Where, Vec<Uuid>>,
    pub ready: bool,
    loading: bool,
    outdated: bool,
}

impl Folders {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let mut this = Self::default();
            this.name_tops(cx);
            cx.observe_global::<Circles>(Self::name_tops).detach();
            cx.observe_global::<HomePeople>(Self::name_tops).detach();
            this.load(cx);
            on_change(cx, &["files"], |this: &mut Self, cx| this.load(cx));
            this
        })
    }

    fn name_tops(&mut self, cx: &mut Context<Self>) {
        self.tops = audiences(cx).into_iter().map(|space| (space, seen_by(space, cx))).collect();
        cx.notify();
    }

    /// The folders at the top, that of the home first.
    pub fn tops(&self) -> impl DoubleEndedIterator<Item = Where> + '_ {
        self.tops.iter().map(|(space, _)| Where::Top(*space))
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.outdated = true;
        if self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            while this.update(cx, |this, _| std::mem::take(&mut this.outdated)).unwrap_or(false) {
                let Ok(answer) = this.update(cx, |_, cx| {
                    let session = Account::session(cx);
                    online(cx, async move { session.folders().await })
                }) else {
                    return;
                };
                if let Ok(all) = answer.await {
                    let _ = this.update(cx, |this, cx| {
                        this.set(all);
                        cx.notify();
                    });
                }
            }
            let _ = this.update(cx, |this, _| this.loading = false);
        })
        .detach();
    }

    fn set(&mut self, all: Vec<FolderPlace>) {
        self.all = all.into_iter().map(|folder| (folder.id, folder)).collect();
        self.sort();
        self.ready = true;
    }

    fn sort(&mut self) {
        self.inside.clear();
        for folder in self.all.values() {
            self.inside.entry(Where::of(folder.space, folder.parent)).or_default().push(folder.id);
        }
        for ids in self.inside.values_mut() {
            ids.sort_by_cached_key(|id| natural(&self.all[id].name));
        }
    }

    /// Knows a folder that somebody opens before the next answer of the hub has it.
    pub fn learn(&mut self, file: &File) {
        if file.kind == FileKind::Folder && file.trashed_at.is_none() && !self.all.contains_key(&file.id) {
            let (id, space, parent, name) = (file.id, file.space, file.parent, file.name.clone());
            self.all.insert(id, FolderPlace { id, space, parent, name, home: file.home.clone() });
            self.sort();
        }
    }

    pub fn get(&self, id: Uuid) -> Option<&FolderPlace> {
        self.all.get(&id)
    }

    /// The folders in a place, in order.
    pub fn inside(&self, place: &Where) -> &[Uuid] {
        self.inside.get(place).map_or(&[], Vec::as_slice)
    }

    pub fn name(&self, place: &Where) -> SharedString {
        match place {
            Where::Top(space) => {
                let top = self.tops.iter().find(|(there, _)| there == space);
                top.map_or("Folder".into(), |(_, name)| name.clone())
            }
            Where::Folder(id) => self.get(*id).map_or("Folder".into(), |folder| folder.name.clone().into()),
            Where::Recent => "Recent".into(),
            Where::Trash => "Trash".into(),
            Where::Found(text) => format!("“{text}”").into(),
        }
    }

    pub fn up(&self, place: &Where) -> Option<Where> {
        match place {
            Where::Folder(id) => self.get(*id).map(|folder| Where::of(folder.space, folder.parent)),
            _ => None,
        }
    }

    /// The way to a place, from the outside in.
    pub fn way_to(&self, place: &Where) -> Vec<Where> {
        let mut way: Vec<Where> = std::iter::successors(Some(place.clone()), |place| self.up(place)).collect();
        way.reverse();
        way
    }

    /// Where new things go in a place, if they can.
    pub fn target(&self, place: &Where) -> Option<Target> {
        match place {
            Where::Top(space) => Some(Target { space: *space, folder: None }),
            Where::Folder(id) => {
                let folder = self.get(*id).filter(|folder| folder.home.as_ref().is_none_or(|home| home.can_edit))?;
                Some(Target { space: folder.space, folder: Some(*id) })
            }
            _ => None,
        }
    }

    /// The folder of another home that one is in or is itself. Things can only be moved within that.
    pub fn share_of(&self, folder: Option<Uuid>) -> Option<Uuid> {
        let folder = self.get(folder?).filter(|folder| folder.home.is_some())?;
        folder.parent.map_or(Some(folder.id), |parent| self.share_of(Some(parent)))
    }

    /// The name of the other home, if this is what it shares and not only something in that.
    pub fn shared_by(&self, folder: Uuid) -> Option<SharedString> {
        let folder = self.get(folder).filter(|folder| folder.parent.is_none())?;
        folder.home.as_ref().map(|home| home.name.clone().into())
    }

    /// A place as text, the way people type it. No name has a slash in it.
    pub fn written(&self, place: &Where) -> String {
        self.way_to(place).iter().map(|step| self.name(step).to_string()).collect::<Vec<_>>().join("/")
    }

    /// Where a typed path leads, from `here` or from the top.
    pub fn find(&self, text: &str, here: &Where) -> Option<Where> {
        let text = text.trim();
        let mut steps = text.split(['/', '\\']).map(str::trim).filter(|step| !step.is_empty());
        let first = steps.next()?;
        let small = first.to_lowercase();
        let starts = match small.as_str() {
            "everyone" => vec![Where::Top(Audience::Home)],
            "me" => vec![Where::Top(Audience::Private)],
            "recent" => vec![Where::Recent],
            "trash" => vec![Where::Trash],
            _ => match self.tops.iter().find(|(_, name)| name.to_lowercase() == small) {
                Some((space, _)) => vec![Where::Top(*space)],
                None => {
                    let from = std::iter::once(here.clone()).chain(self.tops());
                    from.filter_map(|from| self.step(&from, first)).collect()
                }
            },
        };
        let rest: Vec<&str> = steps.collect();
        starts.into_iter().find_map(|start| rest.iter().try_fold(start, |place, step| self.step(&place, step)))
    }

    fn step(&self, from: &Where, name: &str) -> Option<Where> {
        match name {
            "." => Some(from.clone()),
            ".." => self.up(from),
            _ => {
                let name = name.to_lowercase();
                let inside = self.inside(from).iter();
                inside.copied().find(|id| self.all[id].name.to_lowercase() == name).map(Where::Folder)
            }
        }
    }

    /// Places that what is typed so far could become.
    pub fn suggest(&self, text: &str, here: &Where) -> Vec<Where> {
        const MOST: usize = 8;
        let (start, name) = match text.rfind(['/', '\\']) {
            Some(slash) => (self.find(&text[..slash], here), &text[slash + 1..]),
            None => (None, text),
        };
        let name = name.trim().to_lowercase();
        let places: Vec<Where> = match start {
            Some(start) => self.inside(&start).iter().copied().map(Where::Folder).collect(),
            None if text.contains(['/', '\\']) => Vec::new(),
            // Any folder will do as long as nobody said where it is.
            None => {
                let mut folders: Vec<&FolderPlace> =
                    if name.is_empty() { Vec::new() } else { self.all.values().collect() };
                folders.sort_by_cached_key(|folder| natural(&folder.name));
                self.tops().chain(folders.into_iter().map(|folder| Where::Folder(folder.id))).collect()
            }
        };
        let fits = |starts: bool| {
            let (places, name) = (&places, &name);
            places.iter().filter(move |place| {
                let it = self.name(place).to_lowercase();
                it.starts_with(name.as_str()) == starts && it.contains(name.as_str())
            })
        };
        fits(true).chain(fits(false)).take(MOST).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> Folders {
        let folder = |id: u128, parent: u128, name: &str, space| FolderPlace {
            id: Uuid::from_u128(id),
            space,
            parent: (parent > 0).then(|| Uuid::from_u128(parent)),
            name: name.into(),
            home: None,
        };
        let top = |space: Audience| (space, space.label(Uuid::nil(), &[], &[]).into());
        let mut folders = Folders { tops: vec![top(Audience::Home), top(Audience::Private)], ..Folders::default() };
        folders.set(vec![
            folder(1, 0, "Trips", Audience::Home),
            folder(2, 1, "Italy 10", Audience::Home),
            folder(3, 1, "Italy 9", Audience::Home),
            folder(4, 3, "Maps", Audience::Home),
            folder(5, 0, "Taxes", Audience::Private),
        ]);
        folders
    }

    fn at(id: u128) -> Where {
        Where::Folder(Uuid::from_u128(id))
    }

    #[test]
    fn paths_lead_where_they_say() {
        let folders = folders();
        assert_eq!(folders.written(&at(4)), "Everyone at home/Trips/Italy 9/Maps");
        for place in [at(4), at(5), Where::Top(Audience::Private), Where::Trash] {
            assert_eq!(folders.find(&folders.written(&place), &Where::Recent), Some(place));
        }
        let top = Where::Top(Audience::Home);
        assert_eq!(folders.find(r"trips\ITALY 10\", &top), Some(at(2)));
        assert_eq!(folders.find("maps", &at(3)), Some(at(4)));
        assert_eq!(folders.find("../Italy 10", &at(3)), Some(at(2)));
        assert_eq!(folders.find("taxes", &at(3)), Some(at(5)));
        assert_eq!(folders.find("Trips/Spain", &top), None);
        assert_eq!(folders.find(" / ", &top), None);
    }

    #[test]
    fn what_is_typed_finds_folders() {
        let folders = folders();
        assert_eq!(folders.suggest("Everyone at home/Trips/", &at(5)), [at(3), at(2)]);
        assert_eq!(folders.suggest("trips/italy 1", &at(5)), [at(2)]);
        assert_eq!(folders.suggest("ta", &at(1)), [at(5), at(3), at(2)]);
        assert_eq!(folders.suggest("nowhere/x", &at(1)), []);
    }
}
