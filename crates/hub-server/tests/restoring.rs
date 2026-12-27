//! Restores a home from the first page of the app, on a hub that nobody has set up yet.

mod common;

use std::{
    io::{Cursor, Write},
    path::Path,
    time::Duration,
};

use common::{TestHub, back_up, config, family, friends::upload, log, owner_of, program::Program, refusal};
use hub_client::{
    Hub as FoundHub, Session,
    protocol::{Audience, Folder, HubKey, HubLink, PlaceConfig, PreviewSize, ProblemCode, Secret},
};
use hub_postgres::Engine;
use hub_server::{Config, End, Hub, run, stop};
use tokio::{sync::mpsc, task::JoinHandle};
use uuid::Uuid;

fn photo() -> Vec<u8> {
    let picture = image::RgbImage::from_fn(1600, 1200, |x, y| image::Rgb([(x / 7) as u8, (y / 5) as u8, 90]));
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

async fn has_preview(session: &Session, id: Uuid) {
    let there = async {
        while !session.file(id).await.unwrap().has_preview {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), there).await.expect("there is no preview");
}

fn place(path: &Path) -> PlaceConfig {
    PlaceConfig::Folder(Folder { path: path.into() })
}

/// A whole hub, as a program would run it, and what it says whenever it starts.
fn runs(config: &Config) -> (JoinHandle<anyhow::Result<End>>, mpsc::UnboundedReceiver<(HubKey, Option<HubLink>)>) {
    let (started, starts) = mpsc::unbounded_channel();
    let config = config.clone();
    let running = async move { run(&config, |hub| drop(started.send((hub.key, hub.setup_link.clone())))).await };
    (tokio::spawn(running), starts)
}

async fn end(running: JoinHandle<anyhow::Result<End>>, config: &Config) {
    let data = config.data().unwrap();
    assert!(stop(&data).await.unwrap());
    assert_eq!(running.await.unwrap().unwrap(), End::Stopped);
    Engine::halt(&data.join("postgres"), config.postgres_programs.as_deref()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_hub_becomes_the_one_that_was_lost() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let beach = upload(&anna, Audience::Private, "beach.jpg", &photo()).await;
    has_preview(&anna, beach.id).await;
    let before = anna.preview(beach.id, PreviewSize::Small).await.unwrap();
    // The lost hub ran on another system.
    let other = if cfg!(windows) { "posix" } else { "windows" };
    let settings = hub.folder.path().join("postgres/data-19/postgresql.conf");
    let mut settings = std::fs::OpenOptions::new().append(true).open(settings).unwrap();
    writeln!(settings, "dynamic_shared_memory_type = {other}").unwrap();
    drop(settings);
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil, disk.path()).await;
    let (hub_key, saved) = (hub.running.key, anna.save());
    let address = hub.running.address;
    hub.running.stop().await.unwrap();
    drop(hub.folder);

    let computer = tempfile::tempdir().unwrap();
    let data = computer.path().join("hub");
    let config = config(&data, &address.to_string());
    let (running, mut starts) = runs(&config);
    let (new_key, link) = starts.recv().await.unwrap();
    assert_ne!(new_key, hub_key);
    let link: HubLink = link.expect("nobody has set it up");
    let new = FoundHub::from_link(&link).await.unwrap();
    // Whatever is connected to this computer, it is not an error to look.
    new.found_backups(&link).await.unwrap();

    let restore = |at: &Path, key: &str| new.restore(&link, place(at), Secret::new(key));
    assert_eq!(refusal(restore(disk.path(), "0000-1111").await.map(drop).unwrap_err()), ProblemCode::WrongKey);
    let other = hub_blobs::Key::generate().unwrap().reveal().to_string();
    assert_eq!(refusal(restore(disk.path(), &other).await.map(drop).unwrap_err()), ProblemCode::WrongKey);
    let nothing = tempfile::tempdir().unwrap();
    assert_eq!(refusal(restore(nothing.path(), &key).await.map(drop).unwrap_err()), ProblemCode::BadRequest);
    let stranger = HubLink { secret: "guessed".into(), ..link.clone() };
    let guess = new.restore(&stranger, place(disk.path()), Secret::new(&*key)).await;
    assert_eq!(refusal(guess.map(drop).unwrap_err()), ProblemCode::LinkNotValid);

    // After all of that, the right key in the right place still does it.
    let (restored, about) = restore(disk.path(), &key).await.unwrap();
    assert_eq!(about.damaged, 0);
    assert_eq!(starts.recv().await.unwrap(), (hub_key, None));
    let emil = restored.sign_in("emil", "correct horse").await.unwrap();
    let anna = Session::restore(saved).await.unwrap();
    // Nobody waits until all the previews are made again. The photo itself may take a moment to come back.
    let there = async {
        loop {
            match anna.preview(beach.id, PreviewSize::Small).await {
                Ok(preview) => return preview,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    };
    assert_eq!(tokio::time::timeout(Duration::from_secs(20), there).await.unwrap(), before);
    assert_eq!(anna.content(beach.id, 0..u64::MAX).await.unwrap(), photo());

    // It belongs to somebody again, so nobody else can replace it.
    let again = restored.restore(&link, place(disk.path()), Secret::new(&*key)).await;
    assert_eq!(refusal(again.map(drop).unwrap_err()), ProblemCode::LinkNotValid);
    drop(emil);
    end(running, &config).await;

    // Somebody at a terminal gets it from the hub that runs there, just like that.
    let computer = tempfile::tempdir().unwrap();
    let config = common::config(&computer.path().join("hub"), &address.to_string());
    let (running, mut starts) = runs(&config);
    assert_ne!(starts.recv().await.unwrap().0, hub_key);
    let wrong = hub_server::restore_here(&config, place(disk.path()), &other).await.unwrap_err();
    assert!(wrong.to_string().contains("doesn't open the backup"), "{wrong}");
    let (_, is_running) = hub_server::restore_here(&config, place(disk.path()), &key).await.unwrap();
    assert!(is_running);
    assert_eq!(starts.recv().await.unwrap(), (hub_key, None));
    let again = hub_server::restore_here(&config, place(disk.path()), &key).await.unwrap_err();
    assert!(again.to_string().contains("already set up"), "{again}");
    end(running, &config).await;
}

/// The disk is all that is left, whatever the hub was doing when it broke.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_is_good_whenever_the_power_goes_off() {
    log();
    let (mut hub, link) = Program::start().await;
    let emil = owner_of(&link).await;
    let (disk, samples) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let upload = async |name: String| {
        let path = samples.path().join(&name);
        // Nothing makes this smaller, so it takes a moment to copy.
        let content: Vec<u8> = (0..300_000).flat_map(|_| Uuid::new_v4().into_bytes()).collect();
        std::fs::write(&path, &content).unwrap();
        (emil.upload(&path, Audience::Home, None, |_| ()).await.unwrap().id, content)
    };
    let safe = upload("safe.bin".into()).await;
    let key = back_up(&emil, disk.path()).await;

    let config_of = |data: &Path| config(data, "127.0.0.1:0");
    for (round, moment) in [0, 20, 80, 200, 400, 800].into_iter().enumerate() {
        upload(format!("{round}.bin")).await;
        emil.run_backups().await.unwrap();
        tokio::time::sleep(Duration::from_millis(moment)).await;
        hub.power_goes_off().await;

        let computer = tempfile::tempdir().unwrap();
        let config = config_of(&computer.path().join("hub"));
        let (restored, _) = hub_server::restore_here(&config, place(disk.path()), &key).await.unwrap();
        assert_eq!(restored.damaged, 0, "a snapshot appears complete or not at all, {moment} ms");
        // The last one is the new home of the family.
        if round < 5 {
            hub.is_back().await;
            continue;
        }
        let running = Hub::start(&config).await.unwrap();
        let address = running.address.to_string();
        let emil = FoundHub::find(&address).await.unwrap().sign_in("emil", "correct horse").await.unwrap();
        let back = async {
            while emil.content(safe.0, 0..u64::MAX).await.ok().is_none_or(|content| content != safe.1) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), back).await.expect("the file does not come back");
        running.stop().await.unwrap();
        Engine::halt(&config.data.unwrap().join("postgres"), config.postgres_programs.as_deref()).await.unwrap();
    }
}
