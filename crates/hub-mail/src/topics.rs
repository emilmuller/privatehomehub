//! What people can give the AI instructions for: all of their mail, or what comes to one of their accounts.

use futures::future::BoxFuture;
use hub_protocol::{
    Audience,
    wiki::{Topic, WikiTopic},
};
use hub_wiki::Topics;
use uuid::Uuid;

use crate::Mail;

impl Topics for Mail {
    fn topics(&self, user: Uuid, _: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<WikiTopic>>> {
        Box::pin(async move {
            let accounts = self.accounts_of(user)?;
            if accounts.is_empty() {
                return Ok(Vec::new());
            }
            // Nobody else has a say in what happens to somebody's mail.
            let of = |topic: Topic, name: String| WikiTopic {
                applies_to: topic.into(),
                name,
                audience: Audience::Private,
                is_in_every_wiki: false,
            };
            let mut topics = vec![of(Topic::mail(), "All mail".into())];
            for mailbox in self.store(user).await?.mailboxes().await? {
                if accounts.iter().any(|account| account.id == mailbox.id) {
                    topics.push(of(Topic::mail_account(mailbox.id), format!("Mail to {}", mailbox.address)));
                }
            }
            Ok(topics)
        })
    }
}
