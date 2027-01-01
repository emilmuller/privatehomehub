//! What people can give the AI instructions for: everything that they write for everyone at home. The AI of the household
//! reads that, which knows no other wiki than the one that everyone has.

use futures::future::BoxFuture;
use hub_protocol::{
    Audience,
    wiki::{Topic, WikiTopic},
};
use hub_wiki::Topics;
use uuid::Uuid;

use crate::Posts;

impl Topics for Posts {
    fn topics(&self, _: Uuid, _: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<WikiTopic>>> {
        let posts = WikiTopic {
            applies_to: Topic::posts().into(),
            name: "Posts and notes".into(),
            audience: Audience::Home,
            is_in_every_wiki: false,
        };
        Box::pin(async { Ok(vec![posts]) })
    }
}
