//! What the family wants from the hub that it cannot do yet.

use hub_client::protocol::{
    Audience,
    features::{EditFeature, FeatureState},
};

use crate::family::Family;

pub async fn save(family: &Family) -> anyhow::Result<()> {
    let Family { bob, alice, .. } = family;
    for (session, audience, state, title, missing, idea) in [
        (
            alice,
            Audience::Home,
            FeatureState::Done,
            "Show the moon calendar",
            "There is no calendar for the phases of the moon.",
            "",
        ),
        (
            alice,
            Audience::Home,
            FeatureState::Open,
            "Print the week as a page for the fridge",
            "The calendar can be shared and exported, but not printed. There is no way to a printer in the app.",
            "A Print button on the week view that fits the week on one page, with a color for each person.",
        ),
        (
            bob,
            Audience::Private,
            FeatureState::Open,
            "Start the robot vacuum",
            "No plugin can control a robot vacuum, so the assistant can only remind people to press the button on it.",
            "The page Smart home shows the vacuum like a light: start, pause, and which rooms. The assistant can start \
             it when everyone has left.",
        ),
    ] {
        let (title, missing, idea) = (title.into(), missing.into(), idea.into());
        let request = session.add_feature(&EditFeature { title, missing, idea, audience }).await?;
        if state != FeatureState::Open {
            session.settle_feature(request.id, state).await?;
        }
    }
    // It came up again.
    let again = EditFeature {
        title: "Print the week as a page for the fridge".into(),
        audience: Audience::Home,
        ..EditFeature::default()
    };
    bob.add_feature(&again).await?;
    Ok(())
}
