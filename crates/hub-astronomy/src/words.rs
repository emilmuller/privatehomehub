use hub_words::capital;
use jiff::Timestamp;

use crate::{Direction, Place};

/// Such as `south-west`.
pub fn compass(azimuth: f64) -> &'static str {
    const NAMES: [&str; 8] = ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"];
    NAMES[(azimuth / 45.).round() as usize % 8]
}

/// Such as `low in the south-west`.
pub fn where_to_look(direction: Direction) -> String {
    let way = compass(direction.azimuth);
    match direction.height {
        ..15. => format!("low in the {way}"),
        15.0..35. => format!("in the {way}"),
        35.0..60. => format!("halfway up in the {way}"),
        60.0..80. => format!("high in the {way}"),
        _ => "straight above".into(),
    }
}

/// Such as `Low in the south-west around 18:10`.
pub fn hint(direction: Direction, at: Timestamp, place: &Place) -> String {
    format!("{} around {}", capital(&where_to_look(direction)), clock(at, place))
}

/// The hours on the clocks of a place, the way whoever reads it writes them.
pub fn clock(at: Timestamp, place: &Place) -> String {
    let near = Timestamp::from_second((at.as_second() + 30).div_euclid(60) * 60).unwrap_or(at);
    place.region.time(place.zone.to_datetime(near).time())
}
