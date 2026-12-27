use std::{collections::HashMap, sync::Arc};

use parking_lot::Mutex;
use tokio::sync::RwLock;
use uuid::Uuid;

/// What every account or group has one of. Cheap to clone.
///
/// Each is opened once, when somebody needs it, and stays open. Nobody can open one while it is being deleted or after that,
/// because they would bring it back. Something in the background can still be busy with everyone who had an account when it
/// began. No account or group ever gets the id of another, so whatever was deleted stays deleted.
pub struct Places<T>(Arc<Mutex<HashMap<Uuid, Place<T>>>>);

/// Whoever opens or deletes it has the lock for writing.
type Place<T> = Arc<RwLock<Found<T>>>;

#[derive(Clone)]
enum Found<T> {
    /// Nobody has needed it since the hub started.
    Unopened,
    Open(T),
    Deleted,
}

/// For whoever wanted to open what is gone.
pub fn deleted() -> sqlx::Error {
    sqlx::Error::InvalidArgument("this account or group was deleted".to_owned())
}

impl<T> Default for Places<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T> Clone for Places<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Clone> Places<T> {
    /// Opens the one of this account or group, unless it is open.
    pub async fn open<E: From<sqlx::Error>>(
        &self,
        whose: Uuid,
        make: impl AsyncFnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let opened = self.open_if(whose, async || Ok(true), make).await?;
        opened.ok_or_else(|| deleted().into())
    }

    /// The same for whoever only wants to look: `None` if there is nothing yet, or nothing any more.
    pub async fn open_if<E: From<sqlx::Error>>(
        &self,
        whose: Uuid,
        is_there: impl AsyncFnOnce() -> Result<bool, E>,
        make: impl AsyncFnOnce() -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let place = self.place(whose);
        if let Found::Open(opened) = &*place.read().await {
            return Ok(Some(opened.clone()));
        }
        let mut place = place.write().await;
        if let Found::Unopened = &*place
            && is_there().await?
        {
            *place = Found::Open(make().await?);
        }
        Ok(place.opened())
    }

    /// Only if somebody has used it since the hub started. Otherwise it cannot have changed.
    pub fn if_open(&self, whose: Uuid) -> Option<T> {
        self.place(whose).try_read().ok()?.opened()
    }

    pub async fn is_there<E>(&self, whose: Uuid, is_there: impl AsyncFnOnce() -> Result<bool, E>) -> Result<bool, E> {
        let place = self.place(whose);
        let place = place.read().await;
        match &*place {
            Found::Unopened => is_there().await,
            Found::Open(_) => Ok(true),
            Found::Deleted => Ok(false),
        }
    }

    /// Deletes it for good. If that fails, it can be called again, and until then nobody can open it.
    pub async fn remove<E>(&self, whose: Uuid, erase: impl AsyncFnOnce() -> Result<(), E>) -> Result<(), E> {
        let place = self.place(whose);
        let mut place = place.write().await;
        *place = Found::Deleted;
        erase().await
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<T> {
        let places = self.0.lock();
        places.values().filter_map(|place| place.try_read().ok()?.opened()).collect()
    }

    fn place(&self, whose: Uuid) -> Place<T> {
        self.0.lock().entry(whose).or_insert_with(|| Arc::new(RwLock::new(Found::Unopened))).clone()
    }
}

impl<T: Clone> Found<T> {
    fn opened(&self) -> Option<T> {
        match self {
            Self::Open(opened) => Some(opened.clone()),
            Self::Unopened | Self::Deleted => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_was_deleted_is_not_opened_again() {
        let places = Places::<&str>::default();
        let (emil, anna) = (Uuid::now_v7(), Uuid::now_v7());
        let open = async |whose, what| places.open::<sqlx::Error>(whose, async || Ok(what)).await;
        assert_eq!(open(emil, "his").await.unwrap(), "his");
        assert_eq!(open(emil, "another").await.unwrap(), "his");
        assert_eq!(open(anna, "hers").await.unwrap(), "hers");

        // Nobody can use it, even if it is not gone yet.
        let failed = places.remove(emil, async || Err("no connection")).await;
        assert_eq!(failed, Err("no connection"));
        places.remove::<sqlx::Error>(emil, async || Ok(())).await.unwrap();
        assert!(matches!(open(emil, "again").await, Err(sqlx::Error::InvalidArgument(_))));
        let looked = places.open_if::<sqlx::Error>(emil, async || Ok(true), async || Ok("again")).await;
        assert_eq!(looked.unwrap(), None);
        assert!(!places.is_there::<sqlx::Error>(emil, async || Ok(true)).await.unwrap());
        assert_eq!((places.if_open(emil), places.opened()), (None, vec!["hers"]));
    }
}
