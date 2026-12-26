//! Finding places. The hub answers from the map it keeps, so nobody outside hears of it. The way there is for the map app
//! that people use, which knows the traffic and the buses.

use hub_map::Spot;
use hub_protocol::MapPlace;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    Failure, Job, Output, Work,
    whereabouts::{Place, place_or_home},
};
use crate::{secrecy::Secrecy, whereabouts::distance};

#[derive(Deserialize, JsonSchema)]
pub struct FindPlacesInput {
    /// A name, an address or a kind of place, such as "pharmacy" or "Storgata 5, Bergen".
    words: String,
    /// Looks around here. Without it, that is the home.
    #[serde(default)]
    near: Option<Place>,
}

pub struct FindPlaces;

impl Job for FindPlaces {
    type Input = FindPlacesInput;
    const NAME: &'static str = "find_places";
    const ABOUT: &'static str = "Finds addresses, streets, towns, shops, restaurants and other businesses on the map \
        of the hub, with their coordinates, phone number and website. It knows no opening hours: look at the website \
        for those. It knows no routes or travel times either: look those up on the web. For directions, link to \
        https://www.google.com/maps/dir/?api=1&destination=LATITUDE%2CLONGITUDE, or to the map app they prefer. The \
        places the family saved are in the table places, the private ones in the private places.";

    fn title(input: &Self::Input) -> String {
        format!("Searching the map for {}", input.words)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let near = place_or_home(work, input.near).await?;
        let here = near.as_ref().map_or(Spot { latitude: 0., longitude: 0. }, |(_, spot)| *spot);
        let found = work.account.hub.atlas.search(&input.words, here).await;
        if found.is_empty() {
            return Ok("Nothing on the map fits. Try fewer words, or name the town.".into());
        }
        let line = |place: &MapPlace| {
            let spot = Spot { latitude: place.latitude, longitude: place.longitude };
            let mut parts = vec![place.name.clone()];
            parts.extend([&place.kind, &place.address].into_iter().filter(|part| !part.is_empty()).cloned());
            parts.push(format!("{:.5}, {:.5}", spot.latitude, spot.longitude));
            parts.extend(
                near.as_ref()
                    .map(|(name, from)| format!("{} from {name} as the crow flies", distance(spot.distance(*from)))),
            );
            parts.extend(place.phone.clone());
            parts.extend(place.website.clone());
            parts.join(" · ")
        };
        Ok(Output::new(found.iter().map(line).collect::<Vec<_>>().join("\n"), Secrecy::Own))
    }
}
