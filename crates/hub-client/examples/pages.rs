//! How long the hub takes for what each page of the app asks. `cargo run -p hub-client --example pages` asks the test home,
//! best one that `cargo test-home -- --years 12` has filled.

use std::time::Instant;

use hub_client::{
    Hub,
    protocol::{
        Audience,
        calendar::AgendaRequest,
        mail::{FindThreads, Place},
        place::MapArea,
        search::Find,
    },
};
use jiff::civil::date;

macro_rules! time {
    ($($what:literal: $ask:expr),+ $(,)?) => {
        $(
            let mut took = Vec::new();
            let mut said = String::new();
            for _ in 0..3 {
                let begin = Instant::now();
                let answer = $ask.await;
                took.push(begin.elapsed().as_millis());
                said = match answer {
                    Ok(answer) => format!("{} KB", serde_json::to_vec(&answer).map_or(0, |all| all.len() / 1000)),
                    Err(error) => error.to_string(),
                };
            }
            println!("{:<34} {:>6} {:>6} {:>6} ms   {said}", $what, took[0], took[1], took[2]);
        )+
    };
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let who = std::env::args().nth(1).unwrap_or("bob".into());
    let hub = Hub::find("127.0.0.1:7444").await?;
    let bob = hub.sign_in(&who, "123").await?;
    let agenda = |from, to| AgendaRequest { from, to, time_zone: "Europe/Oslo".into(), calendars: vec![] };
    let mails = |place, words: &str| FindThreads { place, words: words.into(), ..Default::default() };
    let find = |text: &str| Find { text: text.into(), most: 20, ..Default::default() };
    time! {
        "me": bob.me(),
        "home": bob.home_page(true),
        "notices": bob.notices(),
        "photo on home": bob.home_photos(),
        "photos, first": bob.photos(None, None),
        "photos, wall": bob.wall(),
        "photos, all since": bob.photos_since(None, None),
        "photos, newest 500": bob.photos_since(None, Some(500)),
        "photos, albums": bob.albums(),
        "photos, people": bob.people_in_photos(),
        "photos, order": bob.deeds(),
        "photos on the map": bob.photos_on_map(&MapArea { south: -80., west: -180., north: 80., east: 180., apart: 10. }),
        "files": bob.files(Audience::Home, None, 0),
        "files, recent": bob.recent(),
        "files, trash": bob.trash(),
        "folders": bob.folders(),
        "mail, inbox": bob.mail_threads(&mails(Place::Inbox(None), "")),
        "mail, archive": bob.mail_threads(&mails(Place::Archive, "")),
        "mail, everywhere": bob.mail_threads(&mails(Place::Everywhere, "")),
        "mail, words": bob.mail_threads(&mails(Place::Everywhere, "invoice")),
        "mail, counts": bob.mail_counts(),
        "mail, overview": bob.mail_overview(),
        "mail, mailboxes": bob.mailboxes(),
        "mail, subscriptions": bob.mail_subscriptions(),
        "mail, people": bob.mail_people("a"),
        "calendars": bob.calendars(),
        "agenda, month": bob.agenda(&agenda(date(2026, 11, 30), date(2027, 1, 10))),
        "agenda, year": bob.agenda(&agenda(date(2026, 1, 1), date(2027, 1, 1))),
        "people": bob.people(),
        "contacts": bob.contacts(),
        "posts": bob.posts(20),
        "screens": bob.screens(),
        "arrangement": bob.arrangement(),
        "wiki": bob.wiki(),
        "recent changes": bob.recent_changes(None),
        "conversations": bob.conversations(),
        "search": bob.find(&find("dentist")),
        "search, two words": bob.find(&find("summer cabin")),
    }
    Ok(())
}
