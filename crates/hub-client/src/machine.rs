use hub_protocol::machine::{LogPage, LogQuery, Machine};
use reqwest::Method;

use crate::{Error, Session, hub::read};

/// The computer that the hub runs on, which only administrators see.
impl Session {
    /// How the computer is doing that the hub runs on. Only for administrators.
    pub async fn hub_computer(&self) -> Result<Machine, Error> {
        self.get("/hub/computer").await
    }

    /// The newest lines that one of the programs of the hub has written down. Only for administrators.
    pub async fn hub_logs(&self, query: &LogQuery) -> Result<LogPage, Error> {
        read(self.send(Method::GET, "/hub/computer/logs", |request| request.query(query)).await?).await
    }
}
