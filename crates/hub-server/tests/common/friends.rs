//! Two families whose homes are connected.

use std::time::Duration;

use hub_client::{
    Hub as FoundHub, Session,
    protocol::{Audience, File, homes::HomeState},
};
use uuid::Uuid;

use super::{TestHub, family, form, program::OtherHub};

pub async fn until<T, F: Future<Output = Option<T>>>(what: &str, look: impl Fn() -> F) -> T {
    // A minute, because the computers that run all tests at once are slow.
    for _ in 0..2400 {
        if let Some(found) = look().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never saw {what}")
}

/// Two families whose homes know each other, and the id that each has for the other.
pub struct Friends {
    pub hub: TestHub,
    pub other: OtherHub,
    pub emil: Session,
    pub anna: Session,
    pub kari: Session,
    pub kari_home: Uuid,
    pub our_home: Uuid,
}

pub async fn is_here(session: &Session) -> Uuid {
    until("the other home", || async {
        let homes = session.homes().await.unwrap().homes;
        homes.into_iter().find(|home| home.state == HomeState::Here).map(|home| home.id)
    })
    .await
}

pub async fn friends() -> Friends {
    let (hub, other) = tokio::join!(TestHub::start(), OtherHub::start());
    let (emil, anna) = family(&hub).await;
    let link = other.setup_link();
    let form = hub_client::SignUp { hub_name: Some("Kari's place".into()), ..form("kari", "Kari", "horse correct") };
    let kari = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap();
    let invitation = emil.invite_home(vec![]).await.unwrap();
    kari.connect_home(invitation.link, vec![]).await.unwrap();
    let (kari_home, our_home) = tokio::join!(is_here(&emil), is_here(&kari));
    Friends { hub, other, emil, anna, kari, kari_home, our_home }
}

pub async fn upload(session: &Session, space: Audience, name: &str, content: &[u8]) -> File {
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join(name);
    std::fs::write(&path, content).unwrap();
    session.upload(&path, space, None, |_| {}).await.unwrap()
}
