use hub_protocol::search::{Entry, Find, Finds, ModelServer, Named, SearchModels, SearchStatus};
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Looks through everything in the hub that this person may see.
    pub async fn find(&self, find: &Find) -> Result<Finds, Error> {
        self.post("/search", find).await
    }

    /// Everything that the hub can tell about one thing.
    pub async fn entry(&self, source: &str, id: Uuid) -> Result<Entry, Error> {
        self.ask("/search/entry", &Named { source: source.to_owned(), id }).await
    }

    /// Which models the search uses, and how far they are. Only for administrators.
    pub async fn search_models(&self) -> Result<SearchStatus, Error> {
        self.get("/search/models").await
    }

    /// Tries those that run on another computer first, so it can take a minute or two.
    pub async fn change_search_models(&self, models: &SearchModels) -> Result<SearchStatus, Error> {
        self.put("/search/models", models).await
    }

    /// The names of the models that a program on another computer at home has.
    pub async fn search_model_offers(&self, server: &ModelServer) -> Result<Vec<String>, Error> {
        self.post("/search/models/offers", server).await
    }
}
