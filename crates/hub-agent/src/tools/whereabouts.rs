//! Where people are who share it with whoever the AI works for.

use hub_map::{SURE, Spot};
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work};
use crate::{
    clock,
    secrecy::Secrecy,
    whereabouts::{Located, distance},
};

#[derive(Deserialize, JsonSchema)]
pub struct Place {
    /// What people call it, such as "the school".
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl Place {
    fn spot(&self) -> Spot {
        Spot { latitude: self.latitude, longitude: self.longitude }
    }
}

/// A place somebody named, or the home.
pub async fn place_or_home(work: &Work, place: Option<Place>) -> Result<Option<(String, Spot)>, Failure> {
    if let Some(place) = place {
        return Ok(Some((place.name.clone(), place.spot())));
    }
    let home = work.account.home.home.location().await?;
    Ok(home.map(|home| ("home".into(), Spot { latitude: home.latitude, longitude: home.longitude })))
}

#[derive(Deserialize, JsonSchema)]
pub struct WhereaboutsInput {
    /// Also says how far everybody is from here. Without it, that is the home.
    #[serde(default)]
    from: Option<Place>,
}

pub struct WhereAreThey;

impl Job for WhereAreThey {
    type Input = WhereaboutsInput;
    const NAME: &'static str = "whereabouts";
    const ABOUT: &'static str = "Shows where people are who share it live at this moment with whoever you work for. \
        Others may be anywhere: say that they do not share it, and never guess. It changes all the time, so look again \
        instead of repeating what you saw earlier. People share it only for a while: never write where someone is or \
        was into your memory, your pages or a table. To hear when someone comes or leaves, use create_schedule with \
        only_when_changed.";

    fn title(_: &Self::Input) -> String {
        "Checking shared locations".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let all = account.hub.whereabouts.seen_by(account);
        if all.is_empty() {
            return Ok("Nobody is sharing their location right now.".into());
        }
        let from = place_or_home(work, input.from).await?;
        let zone = clock::zone(&account.time_zone().await?);
        let now = Timestamp::now();
        let lines = futures::future::join_all(all.iter().map(async |shared| {
            let Located { name, spot, accuracy, speed, at, until, .. } = shared;
            let mut parts = Vec::new();
            parts.extend(account.hub.atlas.describe(*spot, accuracy.unwrap_or(0.)).await);
            if let Some((place, from)) = &from {
                parts.push(format!("{} from {place} as the crow flies", distance(spot.distance(*from))));
            }
            // Nobody walks that slowly on purpose.
            match speed {
                Some(speed) if *speed > 0.7 => parts.push(format!("moving at {:.0} km/h", speed * 3.6)),
                Some(_) => parts.push("not moving".into()),
                None => {}
            }
            if let Some(accuracy) = accuracy.filter(|accuracy| *accuracy >= SURE) {
                parts.push(format!("give or take {}", distance(accuracy)));
            }
            let age = now.duration_since(*at).as_secs().max(0);
            parts.push(match age {
                ..90 => "as of now".into(),
                ..5400 => format!("as of {} minutes ago", age / 60),
                _ => format!("as of {}, nothing newer has come since", clock::written(*at, &zone)),
            });
            parts.push(match until {
                Some(until) => format!("shares it until {}", clock::written(*until, &zone)),
                None => "shares it until they stop".into(),
            });
            format!("{name}: {}", parts.join(", "))
        }))
        .await;
        Ok(Output::new(lines.join("\n"), Secrecy::Own))
    }
}
