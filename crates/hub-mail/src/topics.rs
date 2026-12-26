//! What people can give the AI instructions for: all of their mail, or what comes to one of their accounts.

use futures::future::BoxFuture;
use hub_protocol::wiki::{Topic, WikiTopic};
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
            let mut topics = vec![WikiTopic { applies_to: Topic::mail().into(), name: "All mail".into() }];
            for mailbox in self.store(user).await?.mailboxes().await? {
                if accounts.iter().any(|account| account.id == mailbox.id) {
                    let applies_to = Topic::mail_account(mailbox.id).into();
                    topics.push(WikiTopic { applies_to, name: format!("Mail to {}", mailbox.address) });
                }
            }
            Ok(topics)
        })
    }
}
