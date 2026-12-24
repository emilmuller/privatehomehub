//! Passes on to the apps what the database says about changes.

use std::time::Duration;

use hub_live::To;
use sqlx::postgres::PgListener;

use crate::Posts;

const CHANNEL: &str = "posts";

impl Posts {
    /// For as long as the hub runs.
    pub(crate) async fn pass_on(&self) {
        while !matches!(self.listen().await, Err(sqlx::Error::PoolClosed)) {
            tokio::time::sleep(Duration::from_millis(200)).await;
            // What happened in between nobody knows.
            self.0.live.tell_everything(To::Everyone);
        }
    }

    /// Until the connection is lost.
    async fn listen(&self) -> sqlx::Result<()> {
        let mut listener = PgListener::connect_with(&self.0.pool).await?;
        listener.listen(CHANNEL).await?;
        while let Some(news) = listener.try_recv().await? {
            self.0.live.tell(To::Everyone, news.payload());
        }
        Ok(())
    }
}
