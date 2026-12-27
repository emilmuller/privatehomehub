//! Says whose tasks have changed, for the part of the hub that they came from.

use std::collections::HashSet;

use hub_live::RowNews;
use hub_protocol::notices::ThingKind;
use uuid::Uuid;

use crate::ToDos;

/// See [`ToDos::news`].
pub struct News {
    rows: RowNews,
    to_dos: ToDos,
    kind: ThingKind,
}

impl News {
    pub(crate) fn new(rows: RowNews, to_dos: ToDos, kind: ThingKind) -> Self {
        Self { rows, to_dos, kind }
    }

    /// The accounts whose tasks are different now, or may be. It only knows those that somebody has
    /// [`look`](ToDos::look)ed at since the hub started.
    pub async fn next(&mut self) -> HashSet<Uuid> {
        loop {
            let ids = match self.rows.next().await {
                Ok(rows) => rows.ids,
                Err(_) => None,
            };
            let whose = self.to_dos.whose(self.kind, ids.as_deref());
            if !whose.is_empty() {
                return whose;
            }
        }
    }
}
