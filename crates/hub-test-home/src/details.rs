//! What the family looks up about each other. Not everyone can see all of it, and none of it belongs to anybody.

use hub_client::{
    Session,
    protocol::{Audience, tables::SetField},
};

use crate::family::Family;

/// Returns the group that the parents are in.
pub async fn save(family: &Family) -> anyhow::Result<Audience> {
    let Family { bob, alice, emma, leo, .. } = family;
    let person = async |session: &Session| anyhow::Ok(session.me().await?.person.id);
    let (bobs, alices, emmas) = (person(bob).await?, person(alice).await?, person(emma).await?);
    let parents = bob.choose_people(Some("Parents".into()), vec![alices]).await?;
    let parents = Audience::Circle(parents.id);
    for (session, about, of, title, is) in [
        (bob, leo.id, parents, "Personal number", "300518 00000"),
        (bob, leo.id, parents, "Passport number", "XX0000000"),
        (bob, leo.id, parents, "Passport expires", "2028-06-14"),
        (alice, leo.id, parents, "Asthma", "Two puffs of the blue inhaler before judo"),
        (alice, leo.id, Audience::Home, "Allergy", "Hazelnuts"),
        (bob, leo.id, Audience::Home, "Locker", "214, code 7-3-9"),
        (bob, leo.id, Audience::Private, "Birthday present", "The red bicycle from the shop at the station"),
        (alice, emmas, parents, "Personal number", "090112 00000"),
        (emma, emmas, Audience::Home, "Shoe size", "38"),
        (bob, bobs, Audience::Private, "Personal number", "140386 00000"),
    ] {
        let field = SetField { of, title: title.into(), is: Some(is.into()), kind: None, before: None };
        session.set_field(about, &field).await?;
    }
    Ok(parents)
}
