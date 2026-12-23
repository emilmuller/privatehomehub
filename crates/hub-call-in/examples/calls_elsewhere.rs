//! A call between somebody at home and somebody who is not, with made-up sound and pictures, in numbers. It is meant for
//! `hub-client/examples/elsewhere.sh`, which puts both behind routers with an internet in between that can be as bad as
//! wanted:
//!
//! `elsewhere.sh <iroh-relay> <homehub-server> <calls_elsewhere> direct 20 50 0`

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use futures::StreamExt;
use hub_call_in::Phone;
use hub_calls::{CallView, Ending, Setup, Stage};
use hub_client::{
    Chats, Hub, Session, SignUp,
    messenger::{ChatKind, View},
};
use tokio::{runtime::Handle, sync::mpsc::UnboundedReceiver};

type Outcome = Result<(), Box<dyn std::error::Error>>;

const PATIENCE: Duration = Duration::from_secs(30);

#[tokio::main]
async fn main() -> Outcome {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let arguments: Vec<String> = std::env::args().collect();
    let [_, place, folder] = arguments.as_slice() else { panic!("calls_elsewhere <home|away> <folder>") };
    let folder = Path::new(folder);
    match place.as_str() {
        "home" => home(folder).await,
        "stays" => stays(folder).await,
        _ => away(folder).await,
    }
}

fn form(username: &str, name: &str) -> SignUp {
    let hub_name = (username == "emil").then(|| "A pretend home".into());
    SignUp { username: username.into(), name: name.into(), password: "correct horse".into(), hub_name }
}

/// Sets up the hub, and leaves somebody at home who picks up.
async fn home(folder: &Path) -> Outcome {
    let link = hub_client::local_setup_link().ok_or("there is no new hub here")?;
    let emil = Hub::from_link(&link).await?.sign_up(&link, form("emil", "Emil")).await?;
    let anna = emil.add_person("Anna").await?;
    let link = emil.invite(anna.id).await?.link.parse()?;
    let anna = Hub::from_link(&link).await?.sign_up(&link, form("anna", "Anna")).await?;
    emil.open_from_anywhere(true).await?;
    let mut changes = Box::pin(emil.changes());
    let has_place = |session: &Session| serde_json::to_value(session.save()).is_ok_and(|it| it.get("place").is_some());
    while !has_place(&emil) {
        _ = tokio::time::timeout(Duration::from_millis(100), changes.next()).await;
    }
    fs::write(folder.join("emil.json"), serde_json::to_vec(&emil.save())?)?;
    fs::write(folder.join("anna.json"), serde_json::to_vec(&anna.save())?)?;
    std::process::Command::new(std::env::current_exe()?).arg("stays").arg(folder).spawn()?;
    Ok(())
}

async fn open(
    folder: &Path,
    name: &str,
) -> Result<(Chats, Phone, UnboundedReceiver<Ending>), Box<dyn std::error::Error>> {
    let session = Session::restore(serde_json::from_slice(&fs::read(folder.join(format!("{name}.json")))?)?).await?;
    println!("{name} is away: {}", session.hub().is_away());
    let own = folder.join(name);
    fs::create_dir_all(&own)?;
    let chats = session.chats(&own).await?;
    let (keeps, up) = (session.clone(), chats.clone());
    tokio::spawn(async move { keeps.keep_up(&up).await });
    let setup = Setup { pretend: true, ..Setup::default() };
    let (phone, ended) = Phone::start(session, chats.clone(), setup, &Handle::current())?;
    Ok((chats, phone, ended))
}

/// Picks up whenever somebody calls, for a while.
async fn stays(folder: &Path) -> Outcome {
    let (_chats, phone, _ended) = open(folder, "anna").await?;
    let mut calls = phone.caller.calls();
    let picks_up = async {
        while calls.changed().await.is_ok() {
            let ringing = calls.borrow_and_update().iter().find(|it| it.stage == Stage::Ringing).map(|it| it.id);
            if let Some(call) = ringing {
                phone.caller.answer(call, true);
            }
            if let [call] = calls.borrow().as_slice() {
                fs::write(folder.join("anna.txt"), in_words(call)).unwrap();
            }
        }
    };
    _ = tokio::time::timeout(Duration::from_secs(90), picks_up).await;
    Ok(())
}

fn in_words(call: &CallView) -> String {
    let quality = call.quality;
    format!(
        "round trip {:>3} ms, sound waits {:>3} ms, {:.1} % made up, room for pictures {:.1} Mbit/s{}",
        quality.round_trip.as_millis(),
        quality.waits.as_millis(),
        quality.made_up * 100.,
        f64::from(quality.room) / 1e6,
        if call.interrupted { ", interrupted" } else { "" }
    )
}

async fn away(folder: &Path) -> Outcome {
    let (chats, phone, mut ended) = open(folder, "emil").await?;
    let knows =
        |view: &View| view.contacts.iter().find(|it| it.name == "Anna" && it.identity.is_some()).map(|it| it.address);
    let mut view = chats.view();
    let anna = tokio::time::timeout(PATIENCE, view.wait_for(|view| knows(view).is_some())).await??.clone();
    let chat = chats.start(ChatKind::Direct, "", "", &[knows(&anna).ok_or("nobody there")?], false)?;
    chats.say(chat, hub_client::messenger::Content::from("Can I call?"))?;
    tokio::time::sleep(Duration::from_secs(3)).await;

    let start = Instant::now();
    phone.caller.call(chat, true);
    let mut calls = phone.caller.calls();
    let talks = |calls: &Vec<CallView>| {
        calls
            .first()
            .is_some_and(|it| matches!(it.stage, Stage::Talking { .. }) && it.others.iter().any(|it| it.speaks))
    };
    tokio::time::timeout(PATIENCE, calls.wait_for(talks)).await??;
    println!("Anna is heard {} ms after calling", start.elapsed().as_millis());
    let start = Instant::now();
    for seconds in [0.5, 1., 2., 3., 5., 8., 12., 16., 20.] {
        tokio::time::sleep_until((start + Duration::from_secs_f64(seconds)).into()).await;
        let Some(call) = calls.borrow().first().cloned() else { return Err("the call is over".into()) };
        println!("{seconds:>4} s  Emil: {}", in_words(&call));
        println!("        Anna: {}", fs::read_to_string(folder.join("anna.txt")).unwrap_or_default());
    }
    let call = calls.borrow().first().map(|call| call.id).ok_or("the call is over")?;
    phone.caller.hang_up(call);
    println!("{:?}", ended.recv().await);
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}
