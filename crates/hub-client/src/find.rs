use hub_protocol::search::{Find, Finds};

use crate::{Error, Session};

impl Session {
    /// Looks through everything in the hub that this person may see.
    pub async fn find(&self, find: &Find) -> Result<Finds, Error> {
        self.post("/search", find).await
    }
}
