//! What there is in the folder and where it belongs.
//!
//! Everything has a [`Node`] that stays the same when it is renamed or moved. [`Layout`] works out where each one
//! belongs from what the hub says. The names at the top are those of the network drive (`drive.rs` in `hub-files`).

use std::{
    collections::{HashMap, HashSet},
    fmt,
    str::FromStr,
};

use data_encoding::HEXLOWER;
use hub_client::protocol::{Audience, Destination, FileKind, TreeItem};
use jiff::tz::TimeZone;
use uuid::Uuid;

/// What something in the folder is, whatever it is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Node {
    /// The folder itself.
    Root,
    Files(Audience),
    Photos(Audience),
    /// Photos that are in no folder, by the month they were taken in.
    Month(Audience, i16, i8),
    /// A file or folder on the hub.
    Item(Uuid),
}

impl Node {
    /// Where things go on the hub that people put here.
    pub fn destination(self, items: &HashMap<Uuid, TreeItem>) -> Option<Destination> {
        match self {
            // Sharing something by mistake is worse than not sharing it.
            Self::Root => Some(Destination { space: Audience::Private, parent: None }),
            Self::Files(space) | Self::Photos(space) | Self::Month(space, ..) => {
                Some(Destination { space, parent: None })
            }
            Self::Item(id) => {
                let folder = items.get(&id).filter(|item| item.kind == FileKind::Folder)?;
                Some(Destination { space: folder.space, parent: Some(id) })
            }
        }
    }

    /// Made for order in the folder, and unknown to the hub.
    pub fn is_ours(self) -> bool {
        !matches!(self, Self::Item(_))
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |space: &Audience| match space {
            Audience::Home => "household",
            Audience::Private => "private",
        };
        match self {
            Self::Root => write!(f, "root"),
            Self::Files(space) => write!(f, "files {}", name(space)),
            Self::Photos(space) => write!(f, "photos {}", name(space)),
            Self::Month(space, year, month) => write!(f, "month {} {year} {month}", name(space)),
            Self::Item(id) => write!(f, "item {id}"),
        }
    }
}

impl FromStr for Node {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut words = text.split(' ');
        let kind = words.next();
        let mut space = || match words.next() {
            Some("household") => Ok(Audience::Home),
            Some("private") => Ok(Audience::Private),
            _ => Err(()),
        };
        Ok(match kind {
            Some("root") => Self::Root,
            Some("files") => Self::Files(space()?),
            Some("photos") => Self::Photos(space()?),
            Some("month") => {
                let space = space()?;
                let mut number = || words.next().ok_or(());
                Self::Month(space, number()?.parse().map_err(drop)?, number()?.parse().map_err(drop)?)
            }
            Some("item") => Self::Item(words.next().ok_or(())?.parse().map_err(drop)?),
            _ => return Err(()),
        })
    }
}

/// BLAKE3 of a content.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Print(pub [u8; 32]);

impl Print {
    pub fn of(item: &TreeItem) -> Option<Self> {
        item.content.as_ref()?.as_ref().try_into().ok().map(Self)
    }

    pub fn bytes(self) -> hub_client::protocol::Bytes {
        self.0.to_vec().into()
    }
}

impl fmt::Debug for Print {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", &HEXLOWER.encode(&self.0)[..8])
    }
}

/// What is written on a file or folder on the disk, so that it is still known after a move or without our books.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tag {
    pub node: Node,
    /// The content on the hub that the one on the disk was made from. `None` for folders.
    pub content: Option<Print>,
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.node)?;
        match self.content {
            Some(content) => write!(f, "/{}", HEXLOWER.encode(&content.0)),
            None => Ok(()),
        }
    }
}

impl FromStr for Tag {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let (node, content) = match text.split_once('/') {
            Some((node, content)) => {
                let content = HEXLOWER.decode(content.as_bytes()).map_err(drop)?;
                (node, Some(Print(content.try_into().map_err(drop)?)))
            }
            None => (text, None),
        };
        Ok(Self { node: node.parse()?, content })
    }
}

/// Where something is: in what, and under which name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Spot {
    pub parent: Node,
    pub name: String,
}

const TOPS: [(Node, &str); 4] = [
    (Node::Files(Audience::Home), "For everyone"),
    (Node::Files(Audience::Private), "Only me"),
    (Node::Photos(Audience::Home), "Photos for everyone"),
    (Node::Photos(Audience::Private), "Photos only for me"),
];

/// Where everything belongs.
#[derive(Default, Debug)]
pub struct Layout {
    pub spots: HashMap<Node, Spot>,
    pub children: HashMap<Node, Vec<Node>>,
}

/// The folder something is in, before it is known under which name.
pub fn parent_of(item: &TreeItem, items: &HashMap<Uuid, TreeItem>) -> Node {
    match item.parent {
        Some(parent) if items.contains_key(&parent) => Node::Item(parent),
        _ if matches!(item.kind, FileKind::Photo | FileKind::Video) => {
            let day = item.taken_at.to_zoned_datetime(TimeZone::UTC).date();
            Node::Month(item.space, day.year(), day.month())
        }
        _ => Node::Files(item.space),
    }
}

impl Layout {
    /// `now` is what something is called on this disk, if it is there. `there` are all names on this disk and what has
    /// them, and `taken` the ones that belong to something the hub does not know yet, both in small letters.
    pub fn new<'a>(
        items: &HashMap<Uuid, TreeItem>,
        now: impl Fn(Node) -> Option<&'a Spot>,
        there: &HashMap<(Node, String), Option<Node>>,
        taken: &HashSet<(Node, String)>,
    ) -> Self {
        let mut layout = Self::default();
        for (node, name) in TOPS {
            layout.put(node, Spot { parent: Node::Root, name: name.into() });
        }
        let mut inside: HashMap<Node, Vec<&TreeItem>> = HashMap::new();
        for item in items.values() {
            let parent = parent_of(item, items);
            if let Node::Month(space, year, month) = parent
                && !layout.spots.contains_key(&parent)
            {
                layout.put(parent, Spot { parent: Node::Photos(space), name: format!("{year:04}-{month:02}") });
            }
            inside.entry(parent).or_default().push(item);
        }
        for (parent, mut items) in inside {
            // Several may have the same name on the hub. Whichever has it on this disk keeps it.
            items.sort_by_cached_key(|item| {
                let has = now(Node::Item(item.id))
                    .is_some_and(|spot| spot.parent == parent && is_numbered(&spot.name, &fitting(&item.name)));
                (!has, item.id)
            });
            let mut numbered_ones = Vec::new();
            let mut used: HashSet<String> = HashSet::new();
            for item in items {
                let node = Node::Item(item.id);
                let wanted = fitting(&item.name);
                let free = |name: &str| {
                    let small = name.to_lowercase();
                    !used.contains(&small) && !taken.contains(&(parent, small))
                };
                let same = now(node).filter(|spot| spot.parent == parent && is_numbered(&spot.name, &wanted));
                let name = match same {
                    Some(spot) if free(&spot.name) => spot.name.clone(),
                    _ => numbered(&wanted, item.kind == FileKind::Folder)
                        .find(|name| free(name))
                        .unwrap_or_else(|| wanted.clone()),
                };
                used.insert(name.to_lowercase());
                if name != wanted {
                    numbered_ones.push((node, wanted));
                }
                layout.put(node, Spot { parent, name });
            }
            // The number was for another one. If that is gone, it goes too.
            for (node, wanted) in numbered_ones {
                let small = wanted.to_lowercase();
                if there.get(&(parent, small.clone())).is_none_or(|it| *it == Some(node))
                    && used.insert(small)
                    && let Some(spot) = layout.spots.get_mut(&node)
                {
                    used.remove(&spot.name.to_lowercase());
                    spot.name = wanted;
                }
            }
        }
        layout
    }

    fn put(&mut self, node: Node, spot: Spot) {
        self.children.entry(spot.parent).or_default().push(node);
        self.spots.insert(node, spot);
    }
}

/// `Letter.pdf`, `Letter (2).pdf`, `Letter (3).pdf` and so on.
pub fn numbered(name: &str, folder: bool) -> impl Iterator<Item = String> + use<> {
    let (stem, ending) = split(name, folder);
    let (stem, ending) = (stem.to_owned(), ending.to_owned());
    std::iter::once(name.to_owned()).chain((2..).map(move |n| format!("{stem} ({n}){ending}")))
}

/// Whether a name is `name`, or that with a number.
pub fn is_numbered(name: &str, of: &str) -> bool {
    if name == of {
        return true;
    }
    let fits = |folder| {
        let (stem, ending) = split(of, folder);
        name.strip_prefix(stem)
            .and_then(|rest| rest.strip_suffix(ending))
            .and_then(|rest| rest.strip_prefix(" (")?.strip_suffix(')'))
            .is_some_and(|n| n.parse::<u32>().is_ok_and(|n| n >= 2) && !n.starts_with(['0', '+']))
    };
    fits(false) || fits(true)
}

pub fn split(name: &str, folder: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !folder => name.split_at(dot),
        _ => (name, ""),
    }
}

/// The name as this system can keep it. The hub has replaced the characters that no system likes already.
pub fn fitting(name: &str) -> String {
    let name = name.trim_end_matches(['.', ' ']);
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let is_device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.chars().count() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c| matches!(c, '0'..='9' | '¹' | '²' | '³')));
    if is_device || name.is_empty() { format!("_{name}") } else { name.into() }
}

/// What programs and systems leave lying around for themselves, or have not finished yet. It stays on this computer.
pub fn is_clutter(name: &str) -> bool {
    const NAMES: [&str; 4] = [".ds_store", "thumbs.db", "desktop.ini", ".localized"];
    const STARTS: [&str; 7] = ["._", "~$", ".~", ".spotlight-", ".trashes", ".fseventsd", ".hub-moving-"];
    const ENDS: [&str; 7] = [".tmp", ".part", ".partial", ".crdownload", ".download", ".swp", ".laccdb"];
    let name = name.to_lowercase();
    NAMES.contains(&name.as_str())
        || STARTS.iter().any(|start| name.starts_with(start))
        || ENDS.iter().any(|end| name.ends_with(end))
}

/// What systems put into every folder by themselves. It may go when the folder goes.
pub fn is_litter(name: &str) -> bool {
    ["desktop.ini", "thumbs.db", ".ds_store", ".localized"].contains(&name.to_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_can_be_read_back() {
        for node in [
            Node::Root,
            Node::Files(Audience::Home),
            Node::Photos(Audience::Private),
            Node::Month(Audience::Home, 2026, 12),
            Node::Item(Uuid::from_u128(7)),
        ] {
            for content in [None, Some(Print([9; 32]))] {
                let tag = Tag { node, content };
                assert_eq!(tag.to_string().parse(), Ok(tag));
            }
        }
        assert!("item".parse::<Tag>().is_err() && "".parse::<Tag>().is_err());
    }

    #[test]
    fn names() {
        assert_eq!(numbered("a.b.pdf", false).nth(1).unwrap(), "a.b (2).pdf");
        assert_eq!(numbered("v1.2", true).nth(2).unwrap(), "v1.2 (3)");
        assert!(is_numbered("a (2).pdf", "a.pdf") && is_numbered("v1.2 (3)", "v1.2") && is_numbered("a", "a"));
        assert!(!is_numbered("a (1).pdf", "a.pdf") && !is_numbered("a (x).pdf", "a.pdf") && !is_numbered("b", "a"));
        assert_eq!(
            ["nul.txt", "Com1", "come", "end. ", "Å.txt"].map(fitting),
            ["_nul.txt", "_Com1", "come", "end", "Å.txt"]
        );
        assert!(is_clutter("~$budget.xlsx") && is_clutter("film.mp4.crdownload") && !is_clutter("notes.txt"));
    }
}
