use std::sync::Arc;

use hub_search::{Key, Part, Shelf, Thing};

use crate::{Audience, HIDDEN};

/// Whoever is further behind than this misses something.
pub(crate) const MOST_WAITING: usize = 256;

/// Things that somebody has just changed.
#[derive(Debug, Clone)]
pub struct News {
    /// Who may know.
    pub audience: Audience,
    pub changes: Arc<[Change]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// As it is now. Of what is gone, only the kind and the title are left.
    pub thing: Thing,
    pub how: How,
}

#[derive(Debug, Clone, PartialEq)]
pub enum How {
    New,
    /// It was here before, with this in it.
    Different {
        before: Vec<Part>,
    },
    Gone,
}

impl Change {
    /// What happens to a thing when it is put on this shelf. Ask before it is.
    pub(crate) async fn of(thing: &Thing, shelf: &Shelf, is_known: bool) -> hub_search::Result<Self> {
        let how = if is_known { How::Different { before: shelf.read(&thing.key).await? } } else { How::New };
        Ok(Self { thing: thing.clone(), how })
    }

    /// What disappears when this is taken from the shelf. Nothing if it does not stand there.
    pub(crate) async fn end_of(key: &Key, shelf: &Shelf) -> hub_search::Result<Option<Self>> {
        let Some(name) = shelf.name_of(key).await? else { return Ok(None) };
        let thing = Thing {
            key: key.clone(),
            version: 0,
            kind: name.kind.into(),
            title: name.title,
            within: String::new(),
            parts: Vec::new(),
            at: None,
            labels: name.labels.into_iter().map(Into::into).collect(),
            with: Vec::new(),
        };
        Ok(Some(Self { thing, how: How::Gone }))
    }

    /// Whether anybody hears of it. The AI listens to all news, so what is hidden from it is none. Only that it is gone is,
    /// without what it was, because the AI could have seen it before.
    pub(crate) fn for_all_ears(mut self) -> Option<Self> {
        if self.thing.labels.iter().any(|label| label == HIDDEN) {
            if self.how != How::Gone {
                return None;
            }
            self.thing.title = String::new();
        }
        Some(self)
    }
}
