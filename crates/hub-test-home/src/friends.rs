//! A second home on the same computer, whose family are friends of the first one: Kari, who owns the hub, Nils, and
//! their daughter Ida. Both homes are connected, and nothing of that leaves the computer.

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::Context;
use hub_client::{
    Hub as Known, Session, SignUp,
    protocol::{FRIENDS_HOME_PORT, HubLink},
};
use hub_server::{Config, Hub};

use crate::{
    chats,
    family::{PASSWORD, form, invite},
};

/// Starts it, and connects it with the home of `first` when somebody moves in.
pub async fn start(first: &Config, address: SocketAddr, data: &Path) -> anyhow::Result<Hub> {
    let mut config = first.clone();
    config.data = Some(data.join("friends"));
    config.listen.set_port(FRIENDS_HOME_PORT);
    config.apps_listen.set_port(first.apps_listen.port() + 1);
    config.database_url = None;
    config.postgres_programs = config.postgres_programs.or_else(|| programs(&data.join("postgres/programs")));
    config.models.get_or_insert_with(|| data.join("models"));
    // It is there to be connected with, not to be lived in.
    (config.no_photo_search, config.no_photo_reading) = (true, true);
    let hub = Hub::start(&config).await?;
    if let Some(link) = &hub.setup_link {
        tracing::info!("Friends move in next door");
        let bob = Known::find(&address.to_string()).await?.sign_in("bob", PASSWORD).await?;
        move_in(link, &bob, data).await?;
        bob.sign_out().await?;
    }
    Ok(hub)
}

/// What the first home has downloaded already.
fn programs(folder: &Path) -> Option<PathBuf> {
    let versions = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path());
    versions.into_iter().find(|version| version.join("bin").is_dir())
}

async fn move_in(link: &HubLink, bob: &Session, data: &Path) -> anyhow::Result<()> {
    let hub = Known::from_link(link).await?;
    let first = SignUp { hub_name: Some("The Hansens".into()), ..form("kari", "Kari Hansen") };
    let kari = hub.sign_up(link, first).await?;
    let nils = invite(&hub, &kari, "nils", "Nils Hansen").await?;
    let ida = kari.add_person("Ida Hansen").await?;
    let (kari_is, nils_is) = (kari.me().await?.person.id, nils.me().await?.person.id);
    for (session, person, picture) in [(&kari, kari_is, "IMG_4236.jpg"), (&nils, nils_is, "IMG_4241.jpg")] {
        // Without internet there are none, and everything else works.
        if let Ok(picture) = fs::read(data.join("samples").join(picture)) {
            session.choose_picture(person, picture).await?;
        }
    }
    let invitation = bob.invite_home(vec![bob.me().await?.person.id]).await?;
    let home = kari.connect_home(invitation.link, vec![kari_is, ida.id]).await?;
    nils.let_find(home.id, nils_is, true).await.context("Nils cannot be found")?;
    chats::with_friends(bob, &kari, &nils, data).await?;
    kari.sign_out().await?;
    nils.sign_out().await?;
    Ok(())
}
