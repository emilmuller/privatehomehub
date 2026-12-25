//! What the family looks up about each other. Not everyone can see all of it, and none of it belongs to anybody.

use hub_client::{
    Session,
    protocol::{Audience, about::Fact},
};
use uuid::Uuid;

use crate::family::Family;

/// Returns the group that the parents are in.
pub async fn save(family: &Family) -> anyhow::Result<Audience> {
    let Family { bob, alice, emma, leo, .. } = family;
    let person = async |session: &Session| anyhow::Ok(session.me().await?.person.id);
    let (bobs, alices, emmas) = (person(bob).await?, person(alice).await?, person(emma).await?);
    let parents = bob.choose_people(Some("Parents".into()), vec![alices]).await?;
    let parents = Audience::Circle(parents.id);
    for (session, about, audience, category, name, value) in [
        (bob, leo.id, parents, "Documents", "Personal number", "300518 00000"),
        (bob, leo.id, parents, "Documents", "Passport", "XX0000000\nExpires on 14 June 2028"),
        (alice, leo.id, parents, "Health", "Asthma", "Two puffs of the blue inhaler before judo"),
        (alice, leo.id, Audience::Home, "Health", "Allergy", "Hazelnuts"),
        (bob, leo.id, Audience::Home, "School", "Locker", "214, code 7-3-9"),
        (bob, leo.id, Audience::Private, "", "Birthday present", "The red bicycle from the shop at the station"),
        (alice, emmas, parents, "Documents", "Personal number", "090112 00000"),
        (emma, emmas, Audience::Home, "Sizes", "Shoes", "38"),
        (bob, bobs, Audience::Private, "Documents", "Personal number", "140386 00000"),
    ] {
        let (category, name, value) = (category.into(), name.into(), value.into());
        session.save_fact(&Fact { id: Uuid::now_v7(), audience, about, name, value, category }).await?;
    }
    Ok(parents)
}
