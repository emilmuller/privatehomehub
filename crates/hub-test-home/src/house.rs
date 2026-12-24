use hub_client::{Error, protocol::plugins::BuildPlugin};

use crate::family::Family;

/// A plugin with devices that are only made up. They remember what they were told, so everything can be tried.
pub async fn build(family: &Family) -> Result<(), Error> {
    let code = include_str!("house.js").to_owned();
    let why = "So that there is something to switch on".to_owned();
    family.bob.build_plugin(&BuildPlugin { id: None, code, why }).await.map(drop)
}
