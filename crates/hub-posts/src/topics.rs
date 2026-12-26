//! What people can give the AI instructions for: everything that they write for everyone at home.

use futures::future::BoxFuture;
use hub_protocol::wiki::{Topic, WikiTopic};
use hub_wiki::Topics;
use uuid::Uuid;

use crate::Posts;

impl Topics for Posts {
    fn topics(&self, _: Uuid, _: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<WikiTopic>>> {
        Box::pin(async { Ok(vec![WikiTopic { applies_to: Topic::posts().into(), name: "Posts and notes".into() }]) })
    }
}
