//! Whoever looks for what has to do with something also finds what is attached to it, and the other way around.

use futures::future::BoxFuture;
use hub_index::{Audience, Source, Thing};
use uuid::Uuid;

use crate::Attachments;

/// It has nothing to find itself. The things are on the shelves of whoever can see them, so nobody finds more than that.
impl Source for Attachments {
    fn name(&self) -> &'static str {
        "attachments"
    }

    fn list(&self, _: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn read<'a>(&'a self, _: Audience, _: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn still_there<'a>(&'a self, _: Audience, _: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connected(&self, _: Audience, id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move { Ok(self.store.around(id).await?) })
    }
}
