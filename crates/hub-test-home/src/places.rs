//! Places that the family has saved. Their events take place there, so those are on the map too.

use hub_client::{
    Session,
    protocol::{Audience, NewPlace, SavePlace},
};

const PLACES: [(Audience, &str, &str, f64, f64); 6] = [
    (Audience::Home, "Rose's place", "Bogstadveien 30, Oslo", 59.9272, 10.7205),
    (Audience::Home, "Hillside School", "Stasjonsveien 14, Oslo", 59.9509, 10.6946),
    (Audience::Home, "Riverside Pool", "Middelthuns gate 28, Oslo", 59.9287, 10.7065),
    (Audience::Home, "Sports Hall", "Sørkedalsveien 106, Oslo", 59.9391, 10.6873),
    (Audience::Home, "Concert Hall", "Munkedamsveien 14, Oslo", 59.9138, 10.7296),
    (Audience::Private, "Surprise party", "Damstredet 5, Oslo", 59.9213, 10.7473),
];

pub async fn save(session: &Session) -> anyhow::Result<()> {
    for (audience, name, address, latitude, longitude) in PLACES {
        let place =
            NewPlace { name: name.into(), address: address.into(), latitude, longitude, icon: None, country: None };
        session.save_place(&SavePlace { audience, place }).await?;
    }
    Ok(())
}
