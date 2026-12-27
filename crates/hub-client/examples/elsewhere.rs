//! A device that is not at home, and what the way to its hub is like. `elsewhere.sh` next to this puts a hub and the
//! device behind routers of their own, with an internet in between that can be as bad as wanted.
//!
//! `elsewhere <home|away|moving> <folder that both see>`

use std::{
    fs,
    path::Path,
    pin::pin,
    time::{Duration, Instant},
};

use futures::StreamExt;
use hub_client::{
    Hub, Session, SignUp,
    protocol::{Audience, FromAnywhere},
};

const PHOTO: usize = 8_000_000;

type Outcome = Result<(), Box<dyn std::error::Error>>;

#[tokio::main]
async fn main() -> Outcome {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let arguments: Vec<String> = std::env::args().collect();
    let [_, place, folder] = arguments.as_slice() else { panic!("elsewhere <home|away|moving> <folder>") };
    match place.as_str() {
        "home" => home(Path::new(folder)).await,
        "away" => away(Path::new(folder)).await,
        _ => moving(Path::new(folder)).await,
    }
}

/// Sets up the hub on this computer, and keeps for the device what it would remember.
async fn home(folder: &Path) -> Outcome {
    let link = hub_client::local_setup_link().ok_or("there is no new hub here")?;
    let form = SignUp {
        username: "emil".into(),
        name: "Emil".into(),
        password: "correct horse".into(),
        hub_name: Some("A pretend home".into()),
    };
    let session = Hub::from_link(&link).await?.sign_up(&link, form).await?;
    session.set_from_anywhere(FromAnywhere { on: true, browsers: false }).await?;
    let mut changes = Box::pin(session.changes());
    let has_place = |session: &Session| serde_json::to_value(session.save()).is_ok_and(|it| it.get("place").is_some());
    while !has_place(&session) {
        _ = tokio::time::timeout(Duration::from_millis(100), changes.next()).await;
    }
    session.me().await?; // Says at which addresses it is at home.
    fs::write(folder.join("photo.bin"), noise(PHOTO))?;
    session.upload(&folder.join("photo.bin"), Audience::Private, None, |_| {}).await?;
    fs::write(folder.join("session.new"), serde_json::to_vec(&session.save())?)?;
    fs::rename(folder.join("session.new"), folder.join("session.json"))?;
    Ok(())
}

async fn away(folder: &Path) -> Outcome {
    let saved = serde_json::from_slice(&fs::read(folder.join("session.json"))?)?;
    let begin = Instant::now();
    let session = Session::restore(saved).await?;
    println!("the hub answers after {} ms, away: {}", begin.elapsed().as_millis(), session.hub().address().is_none());
    println!("asking something takes {}", waits(&session, 20).await);

    let photo = session.files(Audience::Private, None, 0).await?.into_iter().next().ok_or("no photo")?;
    let there = folder.join("downloaded.bin");
    let (seconds, meanwhile) = during(&session, session.download(photo.id, &there)).await?;
    println!("a photo comes with {:.1} Mbit/s, asking meanwhile takes {meanwhile}", megabits(seconds));

    let path = folder.join("new.bin");
    fs::write(&path, noise(PHOTO))?;
    let (seconds, meanwhile) = during(&session, session.upload(&path, Audience::Private, None, |_| {})).await?;
    println!("a photo goes with {:.1} Mbit/s, asking meanwhile takes {meanwhile}", megabits(seconds));
    Ok(())
}

/// Asks something all the time, and says when it goes another way or takes long.
async fn moving(folder: &Path) -> Outcome {
    let session = Session::restore(serde_json::from_slice(&fs::read(folder.join("session.json"))?)?).await?;
    tokio::spawn(session.changes().for_each(|_| async {}));
    let (mut was_away, mut answered) = (None, Instant::now());
    loop {
        if tokio::time::timeout(Duration::from_secs(1), session.from_anywhere()).await.is_ok_and(|it| it.is_ok()) {
            let (is_away, silence) = (session.hub().address().is_none(), answered.elapsed().as_millis());
            if was_away.replace(is_away) != Some(is_away) || silence > 1000 {
                println!("the hub answers again after {silence} ms, away: {is_away}");
            }
            answered = Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn megabits(seconds: f64) -> f64 {
    PHOTO as f64 * 8. / 1e6 / seconds
}

/// Something that cannot be made smaller, and that is new every time.
fn noise(length: usize) -> Vec<u8> {
    let mut noise = vec![0; length];
    let mut hash = blake3::Hasher::new();
    hash.update(&std::process::id().to_le_bytes()).finalize_xof().fill(&mut noise);
    noise
}

/// How long `work` takes, and how long small questions take meanwhile.
async fn during<T>(
    session: &Session,
    work: impl Future<Output = Result<T, hub_client::Error>>,
) -> Result<(f64, String), hub_client::Error> {
    let (begin, mut asked) = (Instant::now(), Vec::new());
    let mut work = pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return done.map(|_| (begin.elapsed().as_secs_f64(), summary(asked))),
            wait = ask(session) => asked.push(wait),
        }
    }
}

async fn waits(session: &Session, count: usize) -> String {
    summary(futures::stream::iter(0..count).then(|_| ask(session)).collect().await)
}

async fn ask(session: &Session) -> Duration {
    let begin = Instant::now();
    if let Err(error) = session.from_anywhere().await {
        println!("there was no answer: {error}");
    }
    let wait = begin.elapsed();
    tokio::time::sleep(Duration::from_millis(100)).await;
    wait
}

fn summary(mut waits: Vec<Duration>) -> String {
    waits.sort_unstable();
    let at = |part: usize| waits.get((waits.len() * part / 100).min(waits.len().saturating_sub(1)));
    let [usual, worst] = [50, 100].map(|part| at(part).map_or(0, Duration::as_millis));
    format!("{usual} ms, at worst {worst} ms")
}
