//! A page that the friends have built and send as a copy: who waters which plant.

use std::time::Duration;

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{
        add_ons::SendAddOn,
        ai::{Answer, NewConversation},
    },
};
use uuid::Uuid;

use crate::{pretend_ai::PLANTS, projects::wait};

const NOTE: &str = "We stopped killing our basil with this. Maybe it helps Alice's orchids, too!";

/// Has the assistant of the friends build it, and sends it to this home.
pub async fn send_plants(kari: &Session, home: Uuid) -> anyhow::Result<()> {
    let id = kari.ai().start(&NewConversation::default()).await?.id;
    kari.ai().say(id, PLANTS).await?;
    wait(kari, id).await?;
    // It asks before everyone at home gets something.
    while let Some(call) = kari.ai().conversation(id).await?.calls.into_iter().find(|call| call.waits_for.is_some()) {
        kari.ai().answer(call.id, &Answer::AllowOnce).await?;
        wait(kari, id).await?;
    }
    let page = kari.screens().await?.into_iter().find(|screen| screen.name == "Plants").context("there is no page")?.id;
    // The homes tell each other what they know once they are connected.
    for _ in 0..100 {
        let ready = kari.sendable_add_on(page).await?;
        if ready.to.iter().any(|one| one.id == home && one.can_take_it) {
            let this = SendAddOn { screen: page, home, note: NOTE.into(), mark: ready.mark };
            return Ok(kari.send_add_on(&this).await?);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    anyhow::bail!("the other home does not know what an add-on is")
}
