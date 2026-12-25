//! Places that the family has saved. Their events take place there, so those are on the map too.

use hub_client::{
    Session,
    protocol::{NewPlace, SavePlace, calendar::Audience},
};

const PLACES: [(Audience, &str, &str, f64, f64); 6] = [
    (Audience::Family, "Rose's place", "Bogstadveien 30, Oslo", 59.9272, 10.7205),
    (Audience::Family, "Hillside School", "Stasjonsveien 14, Oslo", 59.9509, 10.6946),
    (Audience::Family, "Riverside Pool", "Middelthuns gate 28, Oslo", 59.9287, 10.7065),
    (Audience::Family, "Sports Hall", "Sørkedalsveien 106, Oslo", 59.9391, 10.6873),
    (Audience::Family, "Concert Hall", "Munkedamsveien 14, Oslo", 59.9138, 10.7296),
    (Audience::OnlyMe, "Surprise party", "Damstredet 5, Oslo", 59.9213, 10.7473),
];

pub async fn save(session: &Session) -> anyhow::Result<()> {
    for (audience, name, address, latitude, longitude) in PLACES {
        let place = NewPlace { name: name.into(), address: address.into(), latitude, longitude };
        session.save_place(&SavePlace { audience, place }).await?;
    }
    Ok(())
}
