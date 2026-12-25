//! Finding places and the way there. The hub answers both from the map it keeps, so nobody outside hears of it.

use futures::future::join_all;
use hub_map::{Spot, Way};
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
        for those. The places the family saved are in the table places, the private ones in the private places.";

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

#[derive(Deserialize, JsonSchema)]
pub struct DirectionsInput {
    /// Without it, the way begins at home.
    #[serde(default)]
    from: Option<Place>,
    to: Place,
    /// Lists every turn as well, not only how long it takes.
    #[serde(default)]
    steps: bool,
}

pub struct Directions;

impl Job for Directions {
    type Input = DirectionsInput;
    const NAME: &'static str = "directions";
    const ABOUT: &'static str = "Says how far it is from one place to another and how long it takes on foot, by bike \
        and by car. It needs coordinates: get them from find_places, whereabouts or the table places. It knows neither \
        traffic nor public transport, so say that the time is without traffic when it matters, and look up buses and \
        trains on the web.";

    fn title(input: &Self::Input) -> String {
        format!("Getting directions to {}", input.to.name)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let Some((from, start)) = place_or_home(work, input.from).await? else {
            return Ok("The hub does not know where the home is, so say where the way begins.".into());
        };
        let goal = Spot { latitude: input.to.latitude, longitude: input.to.longitude };
        let ways = [(Way::Walk, "On foot"), (Way::Bike, "By bike"), (Way::Drive, "By car")];
        let routes = ways.map(|(way, name)| async move {
            match work.account.hub.atlas.route(start, goal, way).await {
                Ok(Some(route)) => {
                    let mut text =
                        format!("{name}: {:.0} min, {}", (route.seconds / 60.).max(1.), distance(route.metres));
                    if input.steps {
                        for step in &route.steps {
                            let street = if step.street.is_empty() { "a road without a name" } else { &step.street };
                            text.push_str(&format!("\n  {:?}: {street}, {}", step.turn, distance(step.metres)));
                        }
                    }
                    text
                }
                Ok(None) => format!("{name}: no way, or too far"),
                Err(error) => {
                    tracing::debug!("no directions: {error:#}");
                    format!("{name}: the map is not available right now")
                }
            }
        });
        let text = format!("From {from} to {}\n{}", input.to.name, join_all(routes).await.join("\n"));
        Ok(Output::new(text, Secrecy::Own))
    }
}
