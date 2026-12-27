//! How the people here get back in when they are locked out. Bob has nothing yet, so that whoever tries things out as him
//! can set it up.

use crate::family::Family;

/// Everybody has to have keys for chats by then.
pub async fn save(family: &Family) -> anyhow::Result<()> {
    let alice = family.alice.me().await?.person.id;
    // Rose asks her daughter when she can't get in.
    family.rose.choose_recovery_contact(alice, 1).await?;
    family.alice.new_recovery_code().await?;
    Ok(())
}
