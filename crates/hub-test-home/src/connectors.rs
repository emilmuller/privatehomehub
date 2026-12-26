//! A made-up MCP server on the same computer. Bob's assistant can use its notebook, and a second one waits until he signs
//! in, to try that as well. Nobody finds it by its name, but its address can be pasted.

use hub_client::{
    Error, Session,
    protocol::{Audience, connectors::NewConnector},
};
use hub_pretend_mcp::Pretend;
use serde_json::json;

use crate::pretend_ai::Say;

/// Always the same one, because the home remembers it. The homes of friends have the ports up to 7482.
const PORT: u16 = 7489;

/// Goes on for as long as the program does.
pub async fn start() {
    match Pretend::start(PORT).await {
        Ok(pretend) => tracing::info!("There is a notebook to connect to at {}/mcp", pretend.address),
        Err(error) => tracing::warn!("The connectors cannot be tried: {error}"),
    }
}

pub async fn connect(bob: &Session) -> Result<(), Error> {
    for (name, path, audience) in
        [("Notebook", "mcp", Audience::Home), ("Private notebook", "private/mcp", Audience::Private)]
    {
        let offers = bob.look_for_connectors(&format!("http://127.0.0.1:{PORT}/{path}")).await?;
        let Some(offer) = offers.into_iter().find(|offer| offer.refused.is_none()) else { continue };
        let new = NewConnector { source: offer.source, name: name.into(), answers: Default::default(), audience };
        bob.add_connector(&new).await?;
    }
    Ok(())
}

/// What the made-up AI does with the notebooks.
pub fn notebook(question: &str, turn: usize) -> Say {
    let is_private = question.contains("private");
    let open = if is_private { "Private_notebook" } else { "Notebook" };
    let first = match () {
        () if is_private => ("Private_notebook__read_notes", json!({})),
        () if question.contains("delete") => ("Notebook__delete_notes", json!({})),
        () => ("Notebook__add_note", json!({ "text": "The door of the shed is broken" })),
    };
    match turn {
        0 => Say { calls: vec![("open_tools", json!({ "groups": [open] }))], ..Say::default() },
        1 => Say { calls: vec![first], ..Say::default() },
        _ => Say { text: "Done.", ..Say::default() },
    }
}
