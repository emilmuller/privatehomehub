use hub_client::{
    Error,
    protocol::apps::{Access, Allowed},
};

use crate::family::Family;

/// Apps that Bob already uses with the hub.
pub async fn connect(family: &Family) -> Result<(), Error> {
    for (name, private) in [("Kitchen tablet", false), ("Thunderbird", true)] {
        let areas = [("calendar".to_owned(), Access::Read)].into();
        family.bob.connect_app(name, Allowed { areas, private }).await?;
    }
    Ok(())
}
