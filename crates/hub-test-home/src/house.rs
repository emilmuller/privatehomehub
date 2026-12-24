use std::{fs, net::SocketAddr, path::Path};

use hub_client::{Hub, Session, protocol::plugins::BuildPlugin};

use crate::family::PASSWORD;

/// Says that this home has it, also when somebody has removed it since.
const MARK: &str = "has-a-house";

/// A plugin with devices that are only made up. They remember what they were told, so everything can be tried.
pub async fn build(owner: &Session, data: &Path) -> anyhow::Result<()> {
    let code = include_str!("house.js").to_owned();
    let why = "So that there is something to switch on".to_owned();
    owner.build_plugin(&BuildPlugin { id: None, code, why }).await?;
    fs::write(data.join(MARK), "")?;
    Ok(())
}

/// For a family that moved in before there was one.
pub async fn build_later(hub: SocketAddr, data: &Path) -> anyhow::Result<()> {
    if data.join(MARK).exists() {
        return Ok(());
    }
    let hub = Hub::find(&format!("127.0.0.1:{}", hub.port())).await?;
    let owner = hub.sign_in("bob", PASSWORD).await?;
    let built = build(&owner, data).await;
    owner.sign_out().await?;
    built
}
