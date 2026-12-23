//! Passes on to the apps what the database says about changes. See `0005_live.sql`.

use std::time::Duration;

use hub_live::{Live, To};
use sqlx::{PgPool, postgres::PgListener};
use tokio::sync::{Notify, mpsc::UnboundedSender};

const CHANNEL: &str = "files";

/// For as long as the hub runs. `changed` hears whose photos may look different on their calendars, `lent`
/// that other homes may have to look again.
pub(crate) async fn pass_on(pool: &PgPool, live: &Live, changed: &UnboundedSender<To>, lent: &Notify) {
    loop {
        if let Err(error) = listen(pool, live, changed, lent).await {
            if matches!(error, sqlx::Error::PoolClosed) {
                return;
            }
            tracing::debug!("Not listening for changes to files: {error}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        // What happened in between nobody knows.
        live.tell_everything(To::Everyone);
        lent.notify_one();
    }
}

async fn listen(pool: &PgPool, live: &Live, changed: &UnboundedSender<To>, lent: &Notify) -> sqlx::Result<()> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen(CHANNEL).await?;
    while let Some(news) = listener.try_recv().await? {
        let (topic, user) = match news.payload().split_once(' ') {
            Some((topic, user)) => (topic, user.parse().map(To::User).ok()),
            None => (news.payload(), Some(To::Everyone)),
        };
        if let Some(to) = user {
            live.tell(to, topic);
            lent.notify_one();
            let _ = changed.send(to);
        }
    }
    Ok(())
}
