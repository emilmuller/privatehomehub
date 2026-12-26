//! What some of the family plan for Rose's birthday, without her. Everything that a group can have is in it.

use std::{fs, path::Path};

use hub_client::{
    Session,
    protocol::{Audience, Chosen, calendar::CalendarContent},
};
use hub_colors::Hue;
use uuid::Uuid;

use crate::{calendar, chats, family::Family};

const PAPERS: [(&str, &str); 2] = [
    ("Guest list.md", "# Guest list\n\n- [x] Karl's sister\n- [x] The book club\n- [ ] The neighbours from number 9\n"),
    (
        "Speech.md",
        "# Speech\n\nEmma says something about the summers with her, and Bob keeps it under five minutes this time.\n",
    ),
];
const PHOTOS: [&str; 4] = ["IMG_4258.jpg", "IMG_4214.jpg", "IMG_4238.jpg", "IMG_4329.jpg"];

pub async fn plan_a_party(family: &Family, data: &Path) -> anyhow::Result<()> {
    let Family { bob, alice, emma, .. } = family;
    let person = async |session: &Session| anyhow::Ok::<Uuid>(session.me().await?.person.id);
    let people = vec![person(alice).await?, person(emma).await?];
    let group = bob.add_group("Rose's birthday".into(), people).await?;
    let of = Audience::Circle(group.id);

    let plans = calendar::add(alice, of, "Rose's birthday", Hue::Pink, Some("🎂"), CalendarContent::Events).await?;
    calendar::plan(alice, plans, &[(1, "Order the cake on Tuesday 17:00"), (2, "Party on Saturday 15:00-19:00")])
        .await?;

    let scratch = data.join("party");
    fs::create_dir_all(&scratch)?;
    for (name, text) in PAPERS {
        let path = scratch.join(name);
        fs::write(&path, text)?;
        emma.upload(&path, of, None, |_| {}).await?;
    }
    fs::remove_dir_all(&scratch)?;
    // Without the internet there are none.
    for photo in PHOTOS.map(|name| data.join("samples").join(name)).iter().filter(|path| path.is_file()) {
        bob.upload(photo, of, None, |_| {}).await?;
    }
    chats::about_the_party(family, &group, data).await?;
    plan_a_trip(family, data).await
}

/// The parents and Emma together, who are no group of their own.
async fn plan_a_trip(Family { alice, emma, .. }: &Family, data: &Path) -> anyhow::Result<()> {
    let all = alice.circles().await?;
    let Some(parents) = all.iter().find(|circle| circle.name.as_deref() == Some("Parents")) else { return Ok(()) };
    let chosen = Chosen { groups: [parents.id].into(), people: [emma.me().await?.person.id].into() };
    let of = Audience::Circle(alice.choose(chosen).await?.id);
    let list = data.join("Packing list.md");
    fs::write(&list, "# Packing list\n\n- [x] Skis for Emma\n- [ ] Head torches\n- [ ] Cards for the evenings\n")?;
    alice.upload(&list, of, None, |_| {}).await?;
    fs::remove_file(&list)?;
    Ok(())
}
