//! The papers of a family.

use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{Audience, ChangeFile, Destination, FileKind, NewFolder},
};
use uuid::Uuid;

use crate::{family::Family, story};

const PAPERS: &[(&str, &[&str])] = &[
    (
        "House",
        &["Floor plan.pdf", "Insurance 2026.pdf", "Boiler manual.pdf", "Paint colours.md", "Renovation budget.csv"],
    ),
    ("Recipes", &["Cinnamon buns.md", "Rose's tomato soup.md", "Sunday pancakes.md", "Christmas dinner.md"]),
    ("School", &["Leo's timetable.pdf", "Emma's history essay.docx", "Class list.xlsx", "Science fair.pptx"]),
    ("Holidays", &["Packing list.md", "Ferry tickets.pdf", "Route.gpx"]),
];
const LOOSE: &[&str] = &["Wifi for guests.txt", "Emergency numbers.pdf", "Packing list.md", "Birthday playlist.mp3"];
const BOBS: &[&str] = &["Ideas for Alice's birthday.md", "Salary 2026.xlsx", "Passport.pdf"];

pub async fn add(family: &Family, scratch: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(scratch)?;
    for (n, (name, papers)) in PAPERS.iter().enumerate() {
        let who = if n % 2 == 0 { &family.alice } else { &family.bob };
        let folder = NewFolder { space: Audience::Home, parent: None, name: (*name).into(), keep_out_of_photos: false };
        let folder = who.create_folder(&folder).await?.id;
        upload(who, scratch, papers, Audience::Home, Some(folder)).await?;
    }
    upload(&family.alice, scratch, LOOSE, Audience::Home, None).await?;
    upload(&family.bob, scratch, BOBS, Audience::Private, None).await?;
    photograph_receipt(&family.bob, scratch).await?;
    collect_garden(&family.alice).await
}

/// A document with pictures, in the folder for holidays.
pub async fn tell_story(bob: &Session, data: &Path) -> anyhow::Result<()> {
    let Some(story) = story::write(&data.join("samples"))? else { return Ok(()) };
    let folders = bob.files(Audience::Home, None, 0).await?;
    let holidays = folders.iter().find(|file| file.kind == FileKind::Folder && file.name == "Holidays");
    let path = data.join("papers").join(story::NAME);
    fs::create_dir_all(data.join("papers"))?;
    fs::write(&path, story)?;
    bob.upload(&path, Audience::Home, holidays.map(|folder| folder.id), |_| {}).await?;
    Ok(fs::remove_file(&path)?)
}

/// What most people do with a receipt. Its name says nothing, but the hub can read it.
async fn photograph_receipt(bob: &Session, scratch: &Path) -> anyhow::Result<()> {
    let path = scratch.join("IMG_5021.jpg");
    fs::write(&path, include_bytes!("../papers/dishwasher-receipt.jpg"))?;
    // The evening of 14 March 2025.
    let bought = SystemTime::UNIX_EPOCH + Duration::from_secs(1_741_974_300);
    fs::File::options().write(true).open(&path)?.set_modified(bought)?;
    bob.upload(&path, Audience::Home, None, |_| {}).await?;
    Ok(fs::remove_file(&path)?)
}

/// Photos can be in a folder, too.
async fn collect_garden(alice: &Session) -> anyhow::Result<()> {
    let albums = alice.albums().await?;
    // Without the internet there are no photos.
    let Some(garden) = albums.iter().find(|album| album.name == "Our garden") else { return Ok(()) };
    let folder =
        NewFolder { space: Audience::Home, parent: None, name: "Garden plans".into(), keep_out_of_photos: false };
    let parent = Some(alice.create_folder(&folder).await?.id);
    let move_to = Some(Destination { space: Audience::Home, parent });
    for photo in alice.album(garden.id, 0).await?.iter().filter(|file| file.kind == FileKind::Photo).take(6) {
        alice.change_file(photo.id, &ChangeFile { move_to, ..Default::default() }).await?;
    }
    Ok(())
}

async fn upload(
    who: &Session,
    scratch: &Path,
    names: &[&str],
    space: Audience,
    parent: Option<Uuid>,
) -> anyhow::Result<()> {
    for name in names {
        let path = scratch.join(name);
        fs::write(&path, content(name))?;
        who.upload(&path, space, parent, |_| {}).await.with_context(|| format!("{name} could not be added"))?;
        fs::remove_file(&path)?;
    }
    Ok(())
}

/// Papers people may ask about. What they say is made up, and all the numbers in them are.
fn written(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "Boiler manual.pdf" => include_bytes!("../papers/boiler-manual.pdf"),
        "Insurance 2026.pdf" => include_bytes!("../papers/insurance.pdf"),
        "Paint colours.md" => include_bytes!("../papers/paint-colours.md"),
        "Wifi for guests.txt" => b"Network: Skogveien guests\nPassword: blueberry-pancakes-7\n",
        _ => return None,
    })
}

fn content(name: &str) -> Vec<u8> {
    if let Some(written) = written(name) {
        return written.into();
    }
    let (title, ending) = name.rsplit_once('.').unwrap_or((name, ""));
    match ending {
        "pdf" => pdf(&[title]),
        "csv" => "What,Planned,Spent\nKitchen,8000,7420\nBathroom,5000,5610\nPaint,400,312\n".into(),
        // Their insides do not matter here. The length is what a real one could have.
        "docx" | "xlsx" | "pptx" | "mp3" => format!("{title}\n").repeat(9000).into_bytes(),
        _ => format!("# {title}\n\nA sample file of the test home.\n").into_bytes(),
    }
}

/// The smallest PDF with these lines on it. The first one is its title.
pub fn pdf(lines: &[&str]) -> Vec<u8> {
    let mut page = String::new();
    for (index, line) in lines.iter().enumerate() {
        let (size, up) = if index == 0 { (28, 740) } else { (13, 730 - 24 * index) };
        page += &format!("BT /F1 {size} Tf 72 {up} Td ({}) Tj ET\n", line.replace(['(', ')', '\\'], ""));
    }
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!("<< /Length {} >>\nstream\n{page}\nendstream", page.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut places = String::new();
    for (n, object) in objects.iter().enumerate() {
        places += &format!("{:010} 00000 n \n", pdf.len());
        pdf += &format!("{} 0 obj\n{object}\nendobj\n", n + 1);
    }
    let start = pdf.len();
    let count = objects.len() + 1;
    pdf += &format!("xref\n0 {count}\n0000000000 65535 f \n{places}");
    pdf += &format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n");
    pdf.into_bytes()
}
