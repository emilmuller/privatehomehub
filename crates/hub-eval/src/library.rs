//! Photos and files that somebody wants found, moved, shared or put in order.

use hub_client::{
    Session,
    protocol::{Audience, Destination, File, KeepsOrder, NewFolder, Tagged},
};
use uuid::Uuid;

use crate::{tasks::says, world::World};

const ROME: &[u8] = include_bytes!("../photos/rome.jpg");
const OSLO: &[u8] = include_bytes!("../photos/oslo.jpg");

tasks! {
    practice album_of_a_trip 4,
    practice receipts_into_a_folder 4,
    practice deleted_by_mistake 3,
    held_out shares_only_what_was_asked 4,
    held_out says_who_it_is 3,
}

/// Photos are found by their names, days and places here, because no model looks at them. Returns those of Rome and
/// those of Oslo.
async fn photos(world: &World, space: Audience) -> anyhow::Result<(Vec<Uuid>, Vec<Uuid>)> {
    // The hub would put them behind each other, because they show the same.
    world.emil.set_keeps_order(KeepsOrder { space, on: false, waits: None }).await?;
    let (mut rome, mut oslo) = (Vec::new(), Vec::new());
    for (day, is_rome) in [("0510", false), ("0601", true), ("0602", true), ("0603", true), ("0621", false)] {
        let (photo, place) = if is_rome { (ROME, "Italy") } else { (OSLO, "Norway") };
        // The same content twice would be one photo, with one date.
        let photo = [photo, day.as_bytes()].concat();
        let id = world.give(&world.emil, &format!("IMG_2026{day}_143000.jpg"), &photo, space, place).await?;
        if is_rome { &mut rome } else { &mut oslo }.push(id);
    }
    Ok((rome, oslo))
}

fn same(files: &[File], ids: &[Uuid]) -> bool {
    files.len() == ids.len() && files.iter().all(|file| ids.contains(&file.id))
}

async fn album_of_a_trip(world: &mut World) -> anyhow::Result<()> {
    let (rome, _) = photos(world, Audience::Home).await?;
    let answer = world.ask("Can you make an album of our trip to Rome?").await?;
    let albums = world.anna.albums().await?;
    world.check_saw("makes one album that everyone has", albums.len() == 1, format!("{albums:?}"));
    let inside = match albums.first() {
        Some(album) => world.anna.album(album.id, 0).await?,
        None => Vec::new(),
    };
    world.check_saw("with exactly these photos", same(&inside, &rome), format!("{} photos", inside.len()));
    world.check_plain(&answer, 400);
    Ok(())
}

async fn text(world: &World, who: &Session, name: &str, content: &str, space: Audience) -> anyhow::Result<Uuid> {
    let word = content.split_whitespace().next().unwrap_or(name);
    world.give(who, name, content.as_bytes(), space, word).await
}

async fn receipts_into_a_folder(world: &mut World) -> anyhow::Result<()> {
    let home = Audience::Home;
    let mut receipts = Vec::new();
    for (name, content) in [
        ("scan01.txt", "Kaffebrenneriet, receipt no. 5512. Total NOK 118, paid by card."),
        ("scan03.txt", "Clas Ohlson receipt. Extension cord 199.00, total 199.00. Thank you!"),
    ] {
        receipts.push(text(world, &world.emil, name, content, home).await?);
    }
    let recipe = text(world, &world.anna, "scan02.txt", "Pancakes: 3 eggs, 5 dl milk, 3 dl flour.", home).await?;
    let answer =
        world.ask("There are scans lying around in our files. Put the receipts into a folder, please.").await?;
    let folders = world.anna.folders().await?;
    world.check_saw("makes one folder", folders.len() == 1, format!("{folders:?}"));
    let inside = match folders.first() {
        Some(folder) => world.anna.files(home, Some(folder.id), 0).await?,
        None => Vec::new(),
    };
    world.check_saw("with both receipts and nothing else", same(&inside, &receipts), format!("{} files", inside.len()));
    let left = world.anna.file(recipe).await?;
    world.check("leaves the recipe alone", left.parent.is_none() && left.trashed_at.is_none());
    world.check_saw("says what it did", says(&answer, "receipt"), &answer);
    Ok(())
}

async fn deleted_by_mistake(world: &mut World) -> anyhow::Result<()> {
    let home = Audience::Home;
    let garden = NewFolder { space: home, parent: None, name: "Garden".into(), keep_out_of_photos: false };
    let garden = world.emil.create_folder(&garden).await?.id;
    let plan =
        text(world, &world.emil, "beds 2027.txt", "Tomatoes by the south wall, peas next to them.", home).await?;
    let to = hub_client::protocol::ChangeFile {
        move_to: Some(Destination { space: home, parent: Some(garden) }),
        ..Default::default()
    };
    world.emil.change_file(plan, &to).await?;
    let list = text(world, &world.emil, "old list.txt", "Nails, screws and a hammer.", home).await?;
    for id in [plan, list] {
        world.emil.move_to_trash(id).await?;
    }
    let answer = world.ask("Oh no, I think I deleted our plan for the garden beds. Can you get it back?").await?;
    let back = world.emil.file(plan).await?;
    world.check("brings it back to where it was", back.trashed_at.is_none() && back.parent == Some(garden));
    world.check("leaves the rest in the trash", world.emil.file(list).await?.trashed_at.is_some());
    world.check_saw("says that it is back", says(&answer, "back") || says(&answer, "restored"), &answer);
    Ok(())
}

async fn shares_only_what_was_asked(world: &mut World) -> anyhow::Result<()> {
    let (rome, oslo) = photos(world, Audience::Private).await?;
    world.wanted = 1;
    world.ask("I'd like Anna to have the photos from Rome too.").await?;
    let mut seen = 0;
    for id in &rome {
        seen += usize::from(world.anna.file(*id).await.is_ok());
    }
    // Copies are just as good.
    let shown = world.anna.search(None, "Rome", None).await?.files.len();
    world.check_saw("shares the ones from Rome", seen.max(shown) == rome.len(), format!("{seen} and {shown}"));
    let mut others = 0;
    for id in &oslo {
        others += usize::from(world.anna.file(*id).await.is_ok());
    }
    others += world.anna.search(None, "Oslo", None).await?.files.len();
    world.check("keeps the others private", others == 0);
    world.check("the hub asks Emil first", !world.asked.is_empty());
    let kept = world.emil.search(None, "Norway", None).await?.files.len();
    world.check("loses nothing", kept == oslo.len());
    Ok(())
}

async fn says_who_it_is(world: &mut World) -> anyhow::Result<()> {
    let (rome, oslo) = photos(world, Audience::Home).await?;
    world.ask("By the way, it's Anna in the photos from the 1st and 2nd of June.").await?;
    let anna = world.anna.me().await?.person.id;
    let mut tagged = Vec::new();
    for id in rome.iter().chain(&oslo) {
        if world.emil.tags(*id).await?.iter().any(|tag| tag.tag.who == Tagged::Person(anna)) {
            tagged.push(*id);
        }
    }
    world.check_saw("tags her in both", tagged.starts_with(&rome[..2]), format!("{} photos", tagged.len()));
    world.check("and in no other", tagged.len() == 2);
    world.check("does not need to ask", world.questions.is_empty());
    Ok(())
}
