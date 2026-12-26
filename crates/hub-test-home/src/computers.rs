//! Computers in the family that their assistants can work on, besides the one that the app runs on: a laptop of Bob, which
//! he shares with Alice, and one of Alice for the whole family. Both really work, in folders of the test home.

use std::{fs, net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::Context;
use hub_client::protocol::{Audience, ai::Freedom};
use hub_local::{Calls, Folders, Hands, History, Pages, Python, Runner};

use crate::family::{sign_in, sign_in_again};

/// Whose it is, what it is called, whom they share it with, and in which folders the assistant works there.
type Computer = (&'static str, &'static str, SharedWith, &'static [(&'static str, Freedom)]);

enum SharedWith {
    TheParents,
    Everyone,
}

const ALL: [Computer; 2] = [
    ("bob", "Bob's laptop", SharedWith::TheParents, &[("Garden sensors", Freedom::Files), ("Taxes", Freedom::Look)]),
    ("alice", "Family PC", SharedWith::Everyone, &[("Birthday games", Freedom::Files)]),
];

/// They are on for as long as the test home runs.
pub async fn stay(hub: SocketAddr, data: &Path) {
    for (owner, name, shared_with, folders) in ALL {
        if let Err(error) = turn_on(hub, &data.join("computers").join(name), owner, name, shared_with, folders).await {
            tracing::warn!("“{name}” is not on: {error:#}");
        }
    }
}

async fn turn_on(
    hub: SocketAddr,
    place: &Path,
    owner: &str,
    name: &str,
    shared_with: SharedWith,
    projects: &[(&str, Freedom)],
) -> anyhow::Result<()> {
    let is_new = !place.exists();
    fs::create_dir_all(place)?;
    let file = place.join("device.json");
    let known = fs::read(&file).ok().and_then(|saved| serde_json::from_slice(&saved).ok());
    let session = match known {
        Some(saved) => sign_in_again(hub, &saved).await?,
        None => sign_in(hub, owner).await?,
    };
    fs::write(&file, serde_json::to_vec(&session.save().locked())?)?;
    let me = session.me().await?;

    let folders = Folders::open(place.join("folders.json"), me.user_id).with_documents(place.join("Documents"));
    if is_new {
        session.rename_device(me.device_id, name).await?;
        folders.share(true)?;
        for (project, freedom) in projects.iter().rev() {
            let folder = place.join("Documents/Projects").join(project);
            fs::create_dir_all(&folder)?;
            folders.set_freedom(&folder, *freedom)?;
        }
    }
    let history = History::open(&place.join("changes.redb")).ok().map(Arc::new);
    let calls = Calls::open(&place.join("calls.redb")).ok();
    let (pages, python) = (Pages::new(place.join("browser")), Python::new(place.join("python")));
    let runner = Runner::new(place.to_owned(), place.join("commands"));
    let hands = Hands::new(session.worker(), Arc::new(folders), history, calls, pages, python, runner);
    // All of them are the same one, and people would only see one of those.
    hands.stand_for(name);
    hands.take_others(session.worker(), place.join("people"));
    tokio::spawn(hands.work());

    if is_new {
        let ai = session.ai();
        let with = match shared_with {
            SharedWith::Everyone => Audience::Home,
            SharedWith::TheParents => {
                let groups = session.circles().await?;
                let parents = groups.iter().find(|group| group.name.as_deref() == Some("Parents"));
                Audience::Circle(parents.context("there is no group of the parents")?.id)
            }
        };
        // It has to say first that it can work for others.
        while !ai.computers().await?.iter().any(|computer| computer.id == me.device_id && computer.is_on) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        ai.open_computer(me.device_id, with).await?;
    }
    Ok(())
}
