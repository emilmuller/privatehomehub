//! What goes from a chat to other homes, for the page Activity. The hub cannot open any of it, so it only says that there
//! was something.

use hub_home::Doer;
use hub_homes::Parcel;
use hub_protocol::HubKey;
use uuid::Uuid;

use crate::{Messages, Result, Sender};

impl Messages {
    /// Somebody of this home sends something to everybody in a chat.
    pub(crate) fn note_sent(&self, me: Sender, chat: Uuid, parcel: Parcel) {
        // Most chats stay at home, and nobody waits for this.
        if !self.lives_here(me.address) || self.0.homes.connected().is_empty() {
            return;
        }
        let (this, doer) = (self.clone(), Doer::now());
        tokio::spawn(async move {
            if let Err(error) = this.write_sent(me.address.account, doer, chat, &parcel).await {
                tracing::warn!(%error, "it could not be noted what went to other homes");
            }
        });
    }

    async fn write_sent(&self, by: Uuid, doer: Option<Doer>, chat: Uuid, parcel: &Parcel) -> Result<()> {
        let (here, there): (Vec<_>, Vec<_>) =
            self.members(chat).await?.into_iter().partition(|who| self.lives_here(*who));
        let there: Vec<HubKey> = there.into_iter().map(|who| who.home).collect();
        let homes: Vec<Uuid> =
            self.0.homes.connected().into_iter().filter(|home| there.contains(&home.key)).map(|home| home.id).collect();
        if homes.is_empty() {
            return Ok(());
        }
        if self.0.vault.has_account(by).await? {
            let doer = doer.unwrap_or_else(|| Doer::new(None, false));
            doer.does(async { self.0.homes.sent(by, homes, parcel) }).await;
            return Ok(());
        }
        // The assistant has no account. Those who read what it wrote hear of it.
        for who in here {
            if self.0.vault.has_account(who.account).await? {
                let homes = homes.iter().copied();
                Doer::new(None, true).does(async { self.0.homes.sent(who.account, homes, parcel) }).await;
            }
        }
        Ok(())
    }
}
