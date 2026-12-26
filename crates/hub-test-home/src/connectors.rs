//! A made-up MCP server on the same computer. Bob's assistant can use its notebook, and a second one waits until he signs
//! in, to try that as well. Nobody finds it by its name, but its address can be pasted.

use hub_client::{
    Error, Session,
    protocol::{Audience, connectors::NewConnector},
};
use hub_pretend_mcp::Pretend;

/// Always the same one, because the home remembers it.
const PORT: u16 = 7482;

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
