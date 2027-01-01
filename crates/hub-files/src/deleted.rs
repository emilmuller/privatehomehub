//! What somebody deleted among the files, as Activity shows it, where Undo restores it.
//!
//! Files and folders stay in their table while they are in the trash, because everybody who saw them finds them on the page
//! Files. So [`hub_postgres::trash`] only has a line about them. It keeps albums and comments itself.

use futures::future::BoxFuture;
use hub_changes::Trash;
use hub_live::To;
use hub_postgres::trash::Thrown;
use hub_protocol::{Audience, changes::CHANGES};
use hub_talk::{COMMENT, Me, say_again, unsay_again};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, albums::ALBUM};

impl Files {
    async fn viewer_of(&self, viewer: hub_changes::Viewer) -> Result<Viewer> {
        self.viewer(viewer.user, viewer.person, viewer.role.is_in_charge()).await
    }

    /// Activity says something else about what was deleted there, for everyone who sees that.
    pub(crate) fn show_deleted(&self, viewer: &Viewer, audience: Uuid) {
        let to = match viewer.space(audience) {
            Audience::Home => To::Everyone,
            Audience::Private => To::User(viewer.user),
            Audience::Circle(circle) => To::User(circle),
        };
        self.0.live.tell(to, CHANGES);
    }
}

impl Trash for Files {
    fn databases(&self, _: hub_changes::Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>> {
        Box::pin(async { Ok(vec![self.0.pool.clone()]) })
    }

    fn restore(&self, viewer: hub_changes::Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            if thing.kind == COMMENT {
                return Ok(say_again(self, &Me::from(viewer), &thing).await?);
            }
            let viewer = self.viewer_of(viewer).await?;
            if thing.kind == ALBUM {
                return Ok(self.restore_album(&viewer, thing.id).await?);
            }
            is_there(self.bring_back(&viewer, thing.id).await)
        })
    }

    fn delete(&self, viewer: hub_changes::Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            if thing.kind == COMMENT {
                return Ok(unsay_again(self, &Me::from(viewer), &thing).await?);
            }
            let viewer = self.viewer_of(viewer).await?;
            if thing.kind == ALBUM {
                return is_there(self.delete_album(&viewer, thing.id).await);
            }
            is_there(self.move_to_trash(&viewer, thing.id, None, true).await)
        })
    }
}

/// Somebody may have deleted it for good, or moved it to where this person does not see it.
fn is_there<T>(done: Result<T>) -> anyhow::Result<bool> {
    match done {
        Ok(_) => Ok(true),
        Err(FilesError::NotFound) => Ok(false),
        Err(error) => Err(error.into()),
    }
}
