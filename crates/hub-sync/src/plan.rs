//! The rules: compares what the hub has, what is on the disk, and what was on both the last time, and says what to do
//! next. Nothing here touches the disk or the hub, so that every case can be tried.
//!
//! What must never happen is that something somebody made is lost. So:
//!
//! - What was changed on one side only goes to the other side. If both were changed, both are kept.
//! - Something is only deleted for everybody if it is exactly what this computer knew of.
//! - Something is only removed from this computer if the hub has the same, or had it and somebody deleted it there.
//! - The folders at the top are not anybody's to delete. If one is gone, it comes back with everything in it.
//!
//! A plan holds steps that can be done in this order. After that everything is compared again, because the world goes
//! on in the meantime.

use std::collections::{HashMap, HashSet};

use hub_client::protocol::{Destination, FileKind, Seen, TreeItem, TreeSpace};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    disk::{Entry, join, name, parent},
    place::{Layout, Node, Print, Spot, Tag, fitting, is_clutter, is_litter, numbered},
};

/// How something was when the hub and the disk were last the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub spot: Spot,
    /// See [`Entry::key`]. Zero if it is not known.
    pub key: u64,
    pub revision: u64,
    pub content: Option<Print>,
    /// The hub was restored from a backup and has an older version than this one.
    pub is_newer: bool,
}

/// Everything on the disk, by folder.
#[derive(Debug, Default, Clone)]
pub struct Local(pub HashMap<String, Vec<Entry>>);

/// What a step or a trouble is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Who {
    Known(Node),
    /// Something the hub does not know, by its key.
    New(u64),
}

/// What is going on besides.
#[derive(Debug, Default)]
pub struct Meanwhile {
    /// Leave these alone.
    pub skip: HashSet<Who>,
    /// New files on their way to the hub. It may have one before we hear that it arrived.
    pub arriving: Vec<(Destination, String)>,
    /// The hub refused to move these, so they go back.
    pub refused: HashSet<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    MakeFolder {
        node: Node,
        at: String,
    },
    /// Says what something is that is there already, and not whether its content is the one on the hub.
    PutTag {
        at: String,
        tag: Tag,
        key: u64,
    },
    /// It is not on the hub any more, but somebody changed it here. So it is something new.
    TakeTag {
        node: Node,
        at: String,
        key: u64,
    },
    /// Gives something its own name again that made room for something else.
    GiveBack {
        key: u64,
        from: String,
        to: String,
    },
    MoveHere {
        node: Node,
        key: u64,
        from: String,
        to: String,
        spot: Spot,
    },
    MoveThere {
        id: Uuid,
        name: Option<String>,
        to: Option<Destination>,
        spot: Spot,
    },
    AddFolder {
        at: String,
        key: u64,
        to: Destination,
        spot: Spot,
    },
    MakeFile {
        id: Uuid,
        folder: String,
        name: String,
    },
    Renew {
        id: Uuid,
        at: String,
        key: u64,
    },
    RemoveFile {
        node: Node,
        at: String,
        key: u64,
    },
    /// Something that looks like a file of the hub, which knows nothing about it.
    RemoveShell {
        key: u64,
        at: String,
    },
    RemoveFolder {
        node: Node,
        at: String,
        key: u64,
    },
    Trash {
        id: Uuid,
        seen: Seen,
    },
    Work(Work),
}

/// A step that may take long, because all of a file has to be read or sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    Add {
        at: String,
        key: u64,
        to: Destination,
        name: String,
    },
    Push {
        id: Uuid,
        at: String,
        key: u64,
    },
    /// Finds out whether a file here is the same as the one on the hub.
    Check {
        id: Uuid,
        at: String,
        key: u64,
    },
}

#[derive(Debug, Default)]
pub struct Plan {
    /// What our books should say from now on, before any step is done.
    pub settled: Vec<(Node, Placed)>,
    pub forgotten: Vec<Node>,
    pub steps: Vec<Step>,
    /// Somebody did something that has to wait for something else.
    pub waits: bool,
}

struct Here<'a> {
    path: String,
    entry: &'a Entry,
    /// `None` if it is in a folder that the hub does not know yet.
    parent: Option<Node>,
}

impl Here<'_> {
    fn spot(&self) -> Option<Spot> {
        Some(Spot { parent: self.parent?, name: self.entry.name.clone() })
    }

    fn content(&self) -> Option<Print> {
        self.entry.tag?.content
    }

    /// Looks like a file whose content is on the hub, but the hub does not have it.
    fn is_empty_shell(&self) -> bool {
        !self.entry.is_dir && self.entry.tag.is_some() && !self.entry.whole && !self.entry.changed
    }
}

struct Seer<'a> {
    items: &'a HashMap<Uuid, TreeItem>,
    spaces: &'a [TreeSpace],
    /// Without what only programs understand, and with nothing below it.
    shown: HashMap<Uuid, TreeItem>,
    /// Everything on the hub by the folder it is in.
    inside: HashMap<Uuid, Vec<Uuid>>,
    placed: &'a HashMap<Node, Placed>,
    local: &'a Local,
    meanwhile: &'a Meanwhile,
    known: HashMap<Node, Here<'a>>,
    strangers: Vec<Here<'a>>,
    /// Every path on the disk in small letters, with the key of what is there.
    paths: HashMap<String, u64>,
    /// A program has given these another name for a moment, while it saves.
    away: HashSet<Node>,
    layout: Layout,
    /// What is new on the disk and what is new on the hub, with the same name at the same place.
    pairs: HashMap<Uuid, usize>,
    /// Folders that somebody deleted on the hub, but which hold something here that only programs understand.
    remains: HashSet<Node>,
    /// New folders on the hub, and such remains with the same name at the same place.
    revived: HashMap<Uuid, Node>,
}

pub fn plan(
    items: &HashMap<Uuid, TreeItem>,
    spaces: &[TreeSpace],
    placed: &HashMap<Node, Placed>,
    local: &Local,
    meanwhile: &Meanwhile,
) -> Plan {
    let seer = Seer::new(items, spaces, placed, local, meanwhile);
    let mut plan = Plan::default();
    seer.settle(&mut plan);
    if !plan.forgotten.is_empty() {
        // What was forgotten looks different from here on.
        return plan;
    }
    for stage in [Seer::tags, Seer::folders, Seer::moves_there, Seer::moves_here] {
        stage(&seer, &mut plan);
        if !plan.steps.is_empty() {
            // The same every time, so that what goes wrong once goes wrong again.
            plan.steps.sort_by_key(Step::who);
            return plan;
        }
    }
    seer.contents(&mut plan);
    plan.steps.sort_by_key(Step::who);
    let arrivals = plan.steps.len();
    seer.removals(&mut plan);
    plan.steps[arrivals..].sort_by_key(Step::who);
    plan
}

impl<'a> Seer<'a> {
    fn new(
        items: &'a HashMap<Uuid, TreeItem>,
        spaces: &'a [TreeSpace],
        placed: &'a HashMap<Node, Placed>,
        local: &'a Local,
        meanwhile: &'a Meanwhile,
    ) -> Self {
        let mut inside: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for item in items.values() {
            if let Some(parent) = item.parent {
                inside.entry(parent).or_default().push(item.id);
            }
        }
        let mut hidden = HashSet::new();
        let mut hide: Vec<Uuid> =
            items.values().filter(|item| is_clutter(&fitting(&item.name))).map(|i| i.id).collect();
        while let Some(id) = hide.pop() {
            if hidden.insert(id) {
                hide.extend(inside.get(&id).into_iter().flatten());
            }
        }
        let shown = items.iter().filter(|(id, _)| !hidden.contains(*id)).map(|(id, i)| (*id, i.clone())).collect();
        let mut seer = Self {
            items,
            spaces,
            shown,
            inside,
            placed,
            local,
            meanwhile,
            known: HashMap::new(),
            strangers: Vec::new(),
            paths: HashMap::new(),
            away: HashSet::new(),
            layout: Layout::default(),
            pairs: HashMap::new(),
            remains: HashSet::new(),
            revived: HashMap::new(),
        };
        seer.look();
        seer.remains = seer
            .known
            .iter()
            .filter(|(node, here)| here.entry.is_dir && seer.is_gone(**node) && seer.is_remains(here))
            .map(|(node, _)| *node)
            .collect();
        let name = |here: &Here| Some((here.parent?, here.entry.name.to_lowercase()));
        let known = seer.known.iter().filter_map(|(node, here)| Some((name(here)?, Some(*node))));
        let there: HashMap<_, _> =
            seer.strangers.iter().filter_map(|here| Some((name(here)?, None))).chain(known).collect();
        let remains = seer.remains.iter().map(|node| &seer.known[node]);
        let taken: HashSet<_> = seer.strangers.iter().chain(remains).filter_map(name).collect();
        let known = &seer.known;
        let spots: HashMap<Node, Spot> = known.iter().filter_map(|(node, here)| Some((*node, here.spot()?))).collect();
        let now = |node: Node| placed.get(&node).map(|placed| &placed.spot).or_else(|| spots.get(&node));
        seer.layout = Layout::new(&seer.shown, spaces, now, &there, &taken);
        seer.pair();
        seer
    }

    /// Goes through everything on the disk and finds out what it is.
    fn look(&mut self) {
        let mut folders = vec![(String::new(), Some(Node::Root))];
        while let Some((folder, node)) = folders.pop() {
            for entry in self.local.0.get(&folder).into_iter().flatten() {
                let path = join(&folder, &entry.name);
                self.paths.insert(path.to_lowercase(), entry.key);
                let tagged = entry.tag.map(|tag| tag.node).filter(|node| match node {
                    Node::Root => false,
                    Node::Item(id) => match self.shown.get(id) {
                        Some(item) => (item.kind == FileKind::Folder) == entry.is_dir,
                        None => self.placed.contains_key(node),
                    },
                    _ => entry.is_dir,
                });
                if is_clutter(&entry.name) && !entry.name.starts_with(MOVING) {
                    self.away.extend(tagged);
                    continue;
                }
                let here = Here { path: path.clone(), entry, parent: node };
                let is_it = match tagged {
                    None => None,
                    // A copy may have the same tag. The one that stayed where it was is the original.
                    Some(it) => match self.known.get(&it) {
                        Some(other) if self.is_home(it, other) || !self.is_home(it, &here) => None,
                        _ => Some(it),
                    },
                };
                match is_it {
                    Some(it) => self.strangers.extend(self.known.insert(it, here)),
                    None => self.strangers.push(here),
                }
                if entry.is_dir {
                    folders.push((path, is_it));
                }
            }
        }
        // A folder that turned out to be a copy only after its content was looked at.
        let lost: HashSet<String> =
            self.strangers.iter().filter(|here| here.entry.is_dir).map(|here| here.path.clone()).collect();
        for here in self.known.values_mut().chain(&mut self.strangers) {
            if lost.contains(parent(&here.path)) {
                here.parent = None;
            }
        }
        self.away.retain(|node| !self.known.contains_key(node));
        self.strangers.sort_by(|a, b| a.path.cmp(&b.path));
    }

    fn is_home(&self, node: Node, here: &Here) -> bool {
        self.placed.get(&node).is_some_and(|placed| Some(&placed.spot) == here.spot().as_ref())
    }

    fn pair(&mut self) {
        let mut at: HashMap<(Node, String), usize> = HashMap::new();
        for (index, here) in self.strangers.iter().enumerate() {
            if let Some(parent) = here.parent {
                at.insert((parent, here.entry.name.to_lowercase()), index);
            }
        }
        let mut remains: HashMap<(Node, String), Node> = HashMap::new();
        for node in &self.remains {
            let here = &self.known[node];
            if let Some(parent) = here.parent {
                remains.insert((parent, here.entry.name.to_lowercase()), *node);
            }
        }
        let mut new: Vec<&TreeItem> = self.shown.values().filter(|item| self.is_new_there(item.id)).collect();
        new.sort_by_key(|item| item.id);
        let mut used = HashSet::new();
        for item in new {
            let Some(spot) = self.layout.spots.get(&Node::Item(item.id)) else { continue };
            let place = (spot.parent, fitting(&item.name).to_lowercase());
            if item.kind == FileKind::Folder
                && let Some(node) = remains.remove(&place)
            {
                self.revived.insert(item.id, node);
            } else if let Some(index) = at.get(&place)
                && self.strangers[*index].entry.is_dir == (item.kind == FileKind::Folder)
                && used.insert(*index)
            {
                self.pairs.insert(item.id, *index);
            }
        }
    }

    fn is_gone(&self, node: Node) -> bool {
        matches!(node, Node::Item(id) if !self.shown.contains_key(&id))
    }

    /// Whether nothing is left in this folder but what stays on this computer.
    fn is_remains(&self, folder: &Here) -> bool {
        let mut stays = false;
        for entry in self.local.0.get(&folder.path).into_iter().flatten() {
            if is_clutter(&entry.name) {
                stays |= !is_litter(&entry.name);
                continue;
            }
            let path = join(&folder.path, &entry.name);
            let below = entry.tag.and_then(|tag| self.known.get(&tag.node).map(|here| (tag.node, here)));
            match below {
                Some((node, here))
                    if entry.is_dir && here.path == path && self.is_gone(node) && self.is_remains(here) =>
                {
                    stays = true;
                }
                _ => return false,
            }
        }
        stays
    }

    /// Whether this computer has never had it.
    fn is_new_there(&self, id: Uuid) -> bool {
        let node = Node::Item(id);
        !self.placed.contains_key(&node) && !self.known.contains_key(&node) && !self.away.contains(&node)
    }

    fn skips(&self, node: Node) -> bool {
        self.meanwhile.skip.contains(&Who::Known(node)) || self.away.contains(&node)
    }

    fn skips_new(&self, here: &Here) -> bool {
        self.meanwhile.skip.contains(&Who::New(here.entry.key))
    }

    fn is_arriving(&self, item: &TreeItem) -> bool {
        self.meanwhile.arriving.iter().any(|(to, name)| {
            (to.space, to.parent) == (item.space, item.parent) && name.to_lowercase() == item.name.to_lowercase()
        })
    }

    fn path(&self, node: Node) -> Option<String> {
        if node == Node::Root { Some(String::new()) } else { self.known.get(&node).map(|here| here.path.clone()) }
    }

    fn settle(&self, plan: &mut Plan) {
        for (node, here) in &self.known {
            let Some(want) = self.layout.spots.get(node) else { continue };
            if here.spot().as_ref() != Some(want) {
                continue;
            }
            let was = self.placed.get(node);
            let item = if let Node::Item(id) = node { self.shown.get(id) } else { None };
            let same = item.is_none_or(|item| !here.entry.changed && here.content() == Print::of(item));
            let revision =
                if same { item.map_or(0, |item| item.revision) } else { was.map_or(0, |placed| placed.revision) };
            let placed = Placed {
                spot: want.clone(),
                key: here.entry.key,
                revision,
                content: here.content(),
                is_newer: !same && was.is_some_and(|placed| placed.is_newer),
            };
            if was != Some(&placed) {
                plan.settled.push((*node, placed));
            }
        }
        for node in self.placed.keys() {
            if self.known.contains_key(node) || self.skips(*node) {
                continue;
            }
            let forget = match node {
                Node::Item(id) if self.shown.contains_key(id) => self.went_with_ours(*node) || self.is_changed(*id),
                // Neither here nor there any more. The folders at the top are remembered until nothing refers to them.
                Node::Item(_) => true,
                _ => !self.placed.values().any(|placed| placed.spot.parent == *node),
            };
            if forget {
                plan.forgotten.push(*node);
            }
        }
    }

    /// Whether it is missing here because one of the folders is that are nobody's to delete.
    fn went_with_ours(&self, node: Node) -> bool {
        let mut at = node;
        // Books that lead around in circles are wrong, and then nothing is deleted because of them.
        for _ in 0..1000 {
            if self.known.contains_key(&at) || at == Node::Root {
                return false;
            }
            if at.is_ours() {
                return true;
            }
            match self.placed.get(&at) {
                Some(placed) => at = placed.spot.parent,
                None => return false,
            }
        }
        true
    }

    /// For something that is gone here: whether it, or something in it, is not what this computer knew of.
    fn is_changed(&self, id: Uuid) -> bool {
        let mut next = vec![id];
        // No more often than there are things, in case folders are in each other.
        for _ in 0..self.items.len() {
            let Some(id) = next.pop() else { return false };
            let node = Node::Item(id);
            let Some(item) = self.shown.get(&id).filter(|_| !self.skips(node)) else { continue };
            if let Some(here) = self.known.get(&node) {
                // Somebody took it out of there, or somebody else put it in there.
                if here.parent.is_some() && !self.goes_there(node, here) {
                    return true;
                }
                continue;
            }
            if self.placed.get(&node).is_none_or(|placed| placed.revision != item.revision) {
                return true;
            }
            next.extend(self.inside.get(&id).into_iter().flatten());
        }
        false
    }

    /// Something on the hub and everything below it.
    fn goes_with(&self, id: Uuid) -> Vec<Uuid> {
        let mut all = vec![id];
        let mut next = 0;
        while next < all.len() && all.len() <= self.items.len() {
            all.extend(self.inside.get(&all[next]).into_iter().flatten());
            next += 1;
        }
        all
    }

    /// New things here that turn out to be known, and known ones that are new again.
    fn tags(&self, plan: &mut Plan) {
        let homes: HashMap<(Node, String), Node> = self
            .placed
            .iter()
            .filter(|(node, _)| !self.known.contains_key(node))
            .map(|(node, placed)| ((placed.spot.parent, placed.spot.name.to_lowercase()), *node))
            .collect();
        for here in &self.strangers {
            let Some(parent) = here.parent.filter(|_| !self.skips_new(here)) else { continue };
            // Many programs save by writing a new file and putting it in the place of the old one.
            let Some(node) = homes.get(&(parent, here.entry.name.to_lowercase())) else { continue };
            let Node::Item(id) = node else { continue };
            let Some(item) = self.shown.get(id) else { continue };
            if (item.kind == FileKind::Folder) == here.entry.is_dir && !self.meanwhile.skip.contains(&Who::Known(*node))
            {
                let content = self.placed[node].content;
                let tag = Tag { node: *node, content };
                plan.steps.push(Step::PutTag { at: here.path.clone(), tag, key: here.entry.key });
            }
        }
        // The folders at the top, if somebody made them again or our books are gone.
        for (node, spot) in self.layout.spots.iter().filter(|(node, _)| node.is_ours()) {
            if self.known.contains_key(node) {
                continue;
            }
            let there = self.strangers.iter().find(|here| {
                here.entry.is_dir
                    && here.spot().is_some_and(|here| here.parent == spot.parent && here.name == spot.name)
            });
            if let Some(here) = there.filter(|here| !self.skips_new(here)) {
                let tag = Tag { node: *node, content: None };
                plan.steps.push(Step::PutTag { at: here.path.clone(), tag, key: here.entry.key });
            }
        }
        for (id, index) in &self.pairs {
            let here = &self.strangers[*index];
            if here.entry.is_dir && !self.skips_new(here) {
                let tag = Tag { node: Node::Item(*id), content: None };
                plan.steps.push(Step::PutTag { at: here.path.clone(), tag, key: here.entry.key });
            }
        }
        let remains = self.remains.iter().map(|node| &self.known[node]);
        for here in self.strangers.iter().filter(|here| !here.is_empty_shell()).chain(remains) {
            let Some(name) = name_of_moving(&here.entry.name).filter(|_| !self.skips_new(here)) else { continue };
            let folder = parent(&here.path);
            let to =
                numbered(name, here.entry.is_dir).map(|name| join(folder, &name)).find(|to| self.is_free(to, None));
            if let Some(to) = to {
                plan.steps.push(Step::GiveBack { key: here.entry.key, from: here.path.clone(), to });
            }
        }
        for (id, node) in &self.revived {
            let here = &self.known[node];
            if !self.skips(*node) && !self.skips_new(here) {
                let tag = Tag { node: Node::Item(*id), content: None };
                plan.steps.push(Step::PutTag { at: here.path.clone(), tag, key: here.entry.key });
            }
        }
        let with_new: HashSet<&str> = self.strangers.iter().map(|here| parent(&here.path)).collect();
        for (node, here) in &self.known {
            let Node::Item(id) = node else { continue };
            if self.shown.contains_key(id) || self.skips(*node) {
                continue;
            }
            let survives = if here.entry.is_dir { with_new.contains(here.path.as_str()) } else { here.entry.changed };
            if survives {
                plan.steps.push(Step::TakeTag { node: *node, at: here.path.clone(), key: here.entry.key });
            }
        }
    }

    /// Whether something can have this path. `key` is what it is itself.
    fn is_free(&self, path: &str, key: Option<u64>) -> bool {
        self.paths.get(&path.to_lowercase()).is_none_or(|there| Some(*there) == key)
    }

    /// Whether something is at a place where it does not belong, and nobody put it there on purpose.
    fn is_misplaced(&self, node: Node, here: &Here) -> bool {
        self.layout.spots.get(&node).is_some_and(|want| here.spot().is_some_and(|spot| spot != *want))
            && !self.skips(node)
            && !self.goes_there(node, here)
    }

    fn folders(&self, plan: &mut Plan) {
        for (node, spot) in &self.layout.spots {
            let make = match node {
                Node::Item(id) => {
                    let item = &self.shown[id];
                    item.kind == FileKind::Folder
                        && self.is_new_there(*id)
                        && !self.pairs.contains_key(id)
                        && !self.revived.contains_key(id)
                        && !self.is_arriving(item)
                }
                _ => !self.known.contains_key(node),
            };
            if make
                && !self.skips(*node)
                && let Some(folder) = self.path(spot.parent)
            {
                let at = join(&folder, &spot.name);
                if self.is_free(&at, None) {
                    plan.steps.push(Step::MakeFolder { node: *node, at });
                } else {
                    plan.waits = true;
                }
            }
        }
    }

    fn moves_there(&self, plan: &mut Plan) {
        for (node, here) in &self.known {
            let (Node::Item(id), Some(placed)) = (node, self.placed.get(node)) else { continue };
            let Some(item) = self.shown.get(id).filter(|_| !self.skips(*node)) else { continue };
            let Some(spot) = here.spot() else {
                plan.waits = true;
                continue;
            };
            if spot == placed.spot || !self.goes_there(*node, here) {
                continue;
            }
            let (name, to) = self.wishes(item, &spot, placed);
            plan.steps.push(Step::MoveThere { id: *id, name, to, spot });
        }
        for here in &self.strangers {
            if !here.entry.is_dir || self.skips_new(here) || here.entry.name.starts_with(MOVING) {
                continue;
            }
            let to = here.parent.and_then(|parent| parent.destination(&self.shown, self.spaces));
            if let (Some(to), Some(spot)) = (to, here.spot()) {
                plan.steps.push(Step::AddFolder { at: here.path.clone(), key: here.entry.key, to, spot });
            }
        }
    }

    /// What somebody wants to change on the hub by moving something here.
    fn wishes(&self, item: &TreeItem, spot: &Spot, placed: &Placed) -> (Option<String>, Option<Destination>) {
        let renamed = spot.name != placed.spot.name && spot.name != item.name && !spot.name.starts_with(MOVING);
        let to = Some(spot.parent)
            .filter(|parent| *parent != placed.spot.parent && *parent != Node::Root)
            .and_then(|parent| parent.destination(&self.shown, self.spaces))
            .filter(|to| (to.space, to.parent) != (item.space, item.parent));
        (renamed.then(|| spot.name.clone()), to)
    }

    /// Whether somebody moved it here, and that changes something on the hub.
    fn goes_there(&self, node: Node, here: &Here) -> bool {
        let (Node::Item(id), Some(placed), Some(spot)) = (node, self.placed.get(&node), here.spot()) else {
            return false;
        };
        let Some(item) = self.shown.get(&id) else { return false };
        spot != placed.spot
            && self.layout.spots.get(&node) != Some(&spot)
            && !self.meanwhile.refused.contains(&node)
            && self.wishes(item, &spot, placed) != (None, None)
    }

    fn moves_here(&self, plan: &mut Plan) {
        let mut blocked = Vec::new();
        let mut folders = Vec::new();
        for (node, here) in &self.known {
            let Some(want) = self.layout.spots.get(node) else { continue };
            if here.parent.is_none() {
                // Somebody put it into a new folder, which the hub has to know first.
                plan.waits = true;
                continue;
            }
            if !self.is_misplaced(*node, here) {
                continue;
            }
            let Some(folder) = self.path(want.parent) else {
                // The folder may wait for this one to make room.
                plan.waits = true;
                blocked.push((*node, here));
                continue;
            };
            let to = join(&folder, &want.name);
            if to.strip_prefix(&here.path).is_some_and(|rest| rest.starts_with('/')) {
                // The other one has to come out of this one first.
                plan.waits = true;
                blocked.push((*node, here));
                continue;
            }
            let (key, from) = (here.entry.key, here.path.clone());
            let step = Step::MoveHere { node: *node, key, from, to, spot: want.clone() };
            let is_free = self.is_free(&join(&folder, &want.name), Some(here.entry.key));
            if !is_free {
                plan.waits = true;
                blocked.push((*node, here));
            } else if here.entry.is_dir {
                folders.push(step);
            } else {
                plan.steps.push(step);
            }
        }
        blocked.extend(self.in_the_way());
        // A folder takes everything in it along, and then other paths are different.
        if plan.steps.is_empty() {
            folders.sort_by_key(|step| if let Step::MoveHere { node, .. } = step { Some(*node) } else { None });
            plan.steps.extend(folders.into_iter().next());
        }
        // Two that change places wait for each other, so one steps aside.
        if plan.steps.is_empty() {
            blocked.sort_by_key(|(node, _)| *node);
            let aside = blocked.into_iter().find(|(_, here)| !here.entry.name.starts_with(MOVING));
            if let Some((node, here)) = aside {
                let mut name = format!("{MOVING}{}-{}", here.entry.key, here.entry.name);
                name.truncate(name.floor_char_boundary(255));
                let to = join(parent(&here.path), &name);
                if let Some(parent) = here.parent {
                    let (key, spot) = (here.entry.key, Spot { parent, name });
                    plan.steps.push(Step::MoveHere { node, key, from: here.path.clone(), to, spot });
                }
            }
        }
    }

    /// Folders that nothing is left of on the hub, but not empty yet, where something else should be.
    fn in_the_way(&self) -> Vec<(Node, &Here<'a>)> {
        let gone = self.known.iter().filter(|(node, here)| {
            here.entry.is_dir && !self.layout.spots.contains_key(*node) && !self.remains.contains(*node)
        });
        let gone: HashMap<String, (Node, &Here)> =
            gone.map(|(node, here)| (here.path.to_lowercase(), (*node, here))).collect();
        if gone.is_empty() {
            return Vec::new();
        }
        let wanted = self.layout.spots.iter().filter_map(|(node, spot)| {
            let at = join(&self.path(spot.parent)?, &spot.name);
            (self.path(*node).as_ref() != Some(&at)).then(|| at.to_lowercase())
        });
        wanted.filter_map(|at| gone.get(&at).copied()).collect()
    }

    fn contents(&self, plan: &mut Plan) {
        for (node, here) in &self.known {
            let Node::Item(id) = node else { continue };
            let Some(item) = self.shown.get(id).filter(|_| !here.entry.is_dir && !self.skips(*node)) else { continue };
            let (at, key) = (here.path.clone(), here.entry.key);
            let same = Print::of(item) == here.content();
            // If only its name is here, the older content is all that is left.
            let is_newer = here.entry.whole && self.placed.get(node).is_some_and(|placed| placed.is_newer);
            match (here.entry.changed, same) {
                (false, true) => {}
                (_, false) if is_newer => plan.steps.push(Step::Work(Work::Push { id: *id, at, key })),
                (false, false) => plan.steps.push(Step::Renew { id: *id, at, key }),
                (true, true) => plan.steps.push(Step::Work(Work::Push { id: *id, at, key })),
                (true, false) => plan.steps.push(Step::Work(Work::Check { id: *id, at, key })),
            }
        }
        let paired: HashMap<usize, Uuid> = self.pairs.iter().map(|(id, index)| (*index, *id)).collect();
        for (index, here) in self.strangers.iter().enumerate() {
            let skips = self.skips_new(here) || here.entry.name.starts_with(MOVING);
            if here.entry.is_dir || skips || here.is_empty_shell() {
                continue;
            }
            let (at, key, name) = (here.path.clone(), here.entry.key, here.entry.name.clone());
            if let Some(id) = paired.get(&index) {
                plan.steps.push(Step::Work(Work::Check { id: *id, at, key }));
            } else if let Some(to) = here.parent.and_then(|parent| parent.destination(&self.shown, self.spaces)) {
                plan.steps.push(Step::Work(Work::Add { at, key, to, name }));
            }
        }
        for item in self.shown.values() {
            let node = Node::Item(item.id);
            if item.kind == FileKind::Folder
                || !self.is_new_there(item.id)
                || self.pairs.contains_key(&item.id)
                || self.is_arriving(item)
                || self.skips(node)
            {
                continue;
            }
            let Some(spot) = self.layout.spots.get(&node) else { continue };
            if let Some(folder) = self.path(spot.parent) {
                if !self.is_free(&join(&folder, &spot.name), None) {
                    plan.waits = true;
                    continue;
                }
                plan.steps.push(Step::MakeFile { id: item.id, folder, name: spot.name.clone() });
            }
        }
    }

    fn removals(&self, plan: &mut Plan) {
        // Gone here.
        for node in self.placed.keys() {
            let Node::Item(id) = node else { continue };
            if self.known.contains_key(node) || self.skips(*node) || !self.shown.contains_key(id) {
                continue;
            }
            // If its folder is gone as well, it goes with that.
            let folder = self.items[id].parent.map(Node::Item);
            if folder.is_some_and(|folder| {
                self.placed.contains_key(&folder) && !self.known.contains_key(&folder) && !self.away.contains(&folder)
            }) {
                continue;
            }
            let all = self.goes_with(*id);
            let busy = |id: &Uuid| {
                let node = Node::Item(*id);
                self.known.contains_key(&node) || self.skips(node)
            };
            if all.iter().any(busy) {
                plan.waits = true;
                continue;
            }
            let latest = all.iter().map(|id| self.items[id].revision).max().unwrap_or_default();
            plan.steps.push(Step::Trash { id: *id, seen: Seen { things: all.len() as u64, latest } });
        }
        for here in self.strangers.iter().filter(|here| here.is_empty_shell() && !self.skips_new(here)) {
            plan.steps.push(Step::RemoveShell { key: here.entry.key, at: here.path.clone() });
        }
        // Gone there.
        let mut folders = Vec::new();
        for (node, here) in &self.known {
            let gone = match node {
                Node::Item(id) => !self.shown.contains_key(id),
                _ => !self.layout.spots.contains_key(node),
            };
            if !gone || self.skips(*node) {
                continue;
            }
            if !here.entry.is_dir {
                if !here.entry.changed {
                    plan.steps.push(Step::RemoveFile { node: *node, at: here.path.clone(), key: here.entry.key });
                }
                continue;
            }
            let inside = self.local.0.get(&here.path).into_iter().flatten();
            if inside.clone().all(|entry| is_litter(&entry.name)) {
                folders.push(Step::RemoveFolder { node: *node, at: here.path.clone(), key: here.entry.key });
            }
        }
        plan.steps.extend(folders);
    }
}

/// How something is called while it waits for another one to make room.
pub const MOVING: &str = ".hub-moving-";

/// The name that something had before it made room.
fn name_of_moving(name: &str) -> Option<&str> {
    name.strip_prefix(MOVING)?.split_once('-').map(|(_, name)| name)
}

impl Step {
    pub fn who(&self) -> Who {
        match self {
            Self::MakeFolder { node, .. }
            | Self::TakeTag { node, .. }
            | Self::MoveHere { node, .. }
            | Self::RemoveFile { node, .. }
            | Self::RemoveFolder { node, .. } => Who::Known(*node),
            Self::PutTag { key, .. }
            | Self::GiveBack { key, .. }
            | Self::AddFolder { key, .. }
            | Self::RemoveShell { key, .. } => Who::New(*key),
            Self::MoveThere { id, .. }
            | Self::MakeFile { id, .. }
            | Self::Renew { id, .. }
            | Self::Trash { id, .. } => Who::Known(Node::Item(*id)),
            Self::Work(work) => work.who(),
        }
    }

    /// What to call it when it goes wrong.
    pub fn name<'a>(&'a self, items: &'a HashMap<Uuid, TreeItem>) -> &'a str {
        match self {
            Self::MakeFolder { at, .. }
            | Self::TakeTag { at, .. }
            | Self::PutTag { at, .. }
            | Self::AddFolder { at, .. }
            | Self::Renew { at, .. }
            | Self::RemoveFile { at, .. }
            | Self::RemoveShell { at, .. }
            | Self::RemoveFolder { at, .. }
            | Self::GiveBack { to: at, .. }
            | Self::MoveHere { from: at, .. } => name(at),
            Self::MakeFile { name, .. } => name,
            Self::MoveThere { id, .. } | Self::Trash { id, .. } => items.get(id).map_or("", |item| item.name.as_str()),
            Self::Work(work) => name(work.at()),
        }
    }
}

impl Work {
    pub fn who(&self) -> Who {
        match self {
            Self::Add { key, .. } => Who::New(*key),
            Self::Push { id, .. } | Self::Check { id, .. } => Who::Known(Node::Item(*id)),
        }
    }

    pub fn at(&self) -> &str {
        match self {
            Self::Add { at, .. } | Self::Push { at, .. } | Self::Check { at, .. } => at,
        }
    }
}
