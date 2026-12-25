//! What there is besides streets and houses: shops, cafés, stops, schools, benches. What each of them is called, which
//! icon it has, and how close one has to look to see it.

use crate::{World, labels::Room};

/// Sights of a group have the same color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Food,
    Shop,
    Transport,
    Health,
    Culture,
    School,
    Nature,
    Sport,
    Stay,
    Service,
}

/// Something on the map that people go to.
#[derive(Debug, Clone, PartialEq)]
pub struct Sight {
    /// Empty for a bench or a post box.
    pub name: String,
    /// Such as "Café".
    pub kind: &'static str,
    pub icon: &'static str,
    pub group: Group,
    pub at: World,
    /// What its icon and its name take of the picture, from the upper left corner.
    pub(crate) room: Vec<Room>,
}

impl Sight {
    /// Whether this point of the picture is on it.
    pub fn is_at(&self, x: f32, y: f32) -> bool {
        self.room.iter().any(|[left, top, right, bottom]| (*left..*right).contains(&x) && (*top..*bottom).contains(&y))
    }
}

/// How a kind of sight is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sort {
    pub label: &'static str,
    pub icon: &'static str,
    pub group: Group,
    /// How close one has to look, at least.
    pub from: f32,
    /// The smaller, the more important.
    pub rank: f32,
    /// There is one at every corner. It is small, and it needs no name.
    pub is_small: bool,
}

/// Words of OpenStreetMap for it, what people call it, its icon, and from how close it is shown.
type Row = (&'static str, &'static str, &'static str, f32);

const SORTS: [(Group, f32, &[Row]); 13] = [
    (
        Group::Transport,
        43.,
        &[
            ("aerodrome", "Airport", "plane", 9.),
            ("station", "Station", "train", 12.5),
            ("bus_station", "Bus station", "bus", 13.5),
            ("ferry_terminal", "Ferry terminal", "boat", 12.5),
        ],
    ),
    (
        Group::Health,
        57.,
        &[
            ("hospital", "Hospital", "health", 12.5),
            ("clinic", "Clinic", "health", 15.5),
            ("doctors", "Doctor", "doctor", 15.8),
            ("dentist", "Dentist", "tooth", 16.2),
            ("pharmacy", "Pharmacy", "medicine", 15.5),
            ("veterinary", "Vet", "paw", 15.8),
            ("physiotherapist", "Physiotherapist", "health", 16.5),
            ("nursing_home", "Nursing home", "health", 15.8),
        ],
    ),
    (
        Group::Culture,
        58.,
        &[
            ("museum", "Museum", "museum", 13.5),
            ("theatre", "Theater", "ticket", 14.5),
            ("concert_hall", "Concert hall", "music", 14.5),
            ("music_venue", "Concert hall", "music", 15.),
            ("cinema", "Movie theater", "ticket", 14.8),
            ("arts_centre", "Arts center", "art", 14.8),
            ("gallery", "Gallery", "art", 15.2),
            ("library", "Library", "book", 14.5),
            ("attraction", "Attraction", "star", 14.),
            ("theme_park", "Theme park", "balloon", 13.5),
            ("zoo", "Zoo", "paw", 13.),
            ("aquarium", "Aquarium", "fish", 14.),
            ("castle", "Castle", "museum", 13.5),
            ("manor", "Manor", "museum", 14.5),
            ("ruins", "Ruins", "monument", 15.),
            ("archaeological_site", "Archaeological site", "monument", 15.),
            ("monument", "Monument", "monument", 15.),
            ("place_of_worship", "Place of worship", "worship", 14.8),
            ("viewpoint", "Viewpoint", "eye", 14.8),
            ("community_centre", "Community center", "people", 15.5),
            ("events_venue", "Event venue", "party", 15.5),
            ("nightclub", "Nightclub", "party", 15.8),
        ],
    ),
    (
        Group::School,
        59.,
        &[
            ("university", "University", "school", 13.5),
            ("college", "College", "school", 14.),
            ("school", "School", "school", 14.),
            ("kindergarten", "Kindergarten", "ball", 14.8),
            ("childcare", "Childcare", "ball", 15.5),
            ("music_school", "Music school", "music", 15.5),
            ("driving_school", "Driving school", "car", 16.5),
            ("language_school", "Language school", "school", 16.),
        ],
    ),
    (
        Group::Nature,
        58.5,
        &[
            ("national_park", "National park", "tree", 9.),
            ("nature_reserve", "Nature reserve", "tree", 12.),
            ("protected_area", "Protected area", "tree", 12.),
            ("park", "Park", "tree", 13.2),
            ("forest", "Forest", "tree", 12.5),
            ("wood", "Forest", "tree", 13.5),
            ("garden", "Garden", "flower", 14.5),
            ("cemetery", "Cemetery", "monument", 13.8),
            ("beach", "Beach", "beach", 13.),
            ("peak", "Mountain", "mountain", 11.),
            ("volcano", "Volcano", "mountain", 10.),
            ("waterfall", "Waterfall", "water", 13.),
            ("cave_entrance", "Cave", "mountain", 14.),
            ("spring", "Spring", "water", 15.5),
            ("allotments", "Allotments", "growth", 14.5),
            ("dog_park", "Dog park", "paw", 15.2),
            ("camp_site", "Campground", "tent", 13.5),
            ("caravan_site", "Campground", "tent", 14.),
            ("alpine_hut", "Mountain lodge", "home", 12.),
            ("wilderness_hut", "Cabin", "home", 13.),
            ("picnic_site", "Picnic area", "basket", 15.5),
        ],
    ),
    (
        Group::Sport,
        60.,
        &[
            ("stadium", "Stadium", "trophy", 13.5),
            ("sports_centre", "Sports center", "ball", 14.5),
            ("ice_rink", "Ice rink", "snow", 14.8),
            ("swimming_area", "Swimming area", "water", 14.5),
            ("water_park", "Water park", "water", 14.),
            ("swimming_pool", "Swimming pool", "water", 15.5),
            ("fitness_centre", "Gym", "training", 15.8),
            ("golf_course", "Golf course", "flag", 13.),
            ("miniature_golf", "Mini golf", "flag", 15.),
            ("bowling_alley", "Bowling alley", "ball", 15.),
            ("marina", "Marina", "boat", 13.8),
            ("ski", "Skiing", "snow", 14.),
            ("horse_riding", "Horse riding", "ball", 15.),
        ],
    ),
    (
        Group::Shop,
        61.,
        &[
            ("mall", "Shopping mall", "cart", 14.),
            ("supermarket", "Supermarket", "cart", 14.8),
            ("department_store", "Department store", "cart", 14.8),
            ("marketplace", "Market", "basket", 14.8),
            ("grocery", "Grocery store", "cart", 15.4),
            ("convenience", "Convenience store", "basket", 15.8),
        ],
    ),
    (
        Group::Food,
        62.,
        &[
            ("restaurant", "Restaurant", "food", 15.4),
            ("cafe", "Café", "coffee", 15.4),
            ("fast_food", "Fast food", "food", 15.8),
            ("food_court", "Food court", "food", 15.),
            ("bakery", "Bakery", "bread", 15.6),
            ("pastry", "Pastry shop", "cake", 16.),
            ("confectionery", "Candy store", "cookie", 16.2),
            ("ice_cream", "Ice cream", "ice-cream", 15.8),
            ("bar", "Bar", "wine", 15.8),
            ("pub", "Pub", "beer", 15.8),
            ("biergarten", "Beer garden", "beer", 15.8),
            ("brewery", "Brewery", "beer", 15.8),
            ("greengrocer", "Greengrocer", "carrot", 16.),
            ("butcher", "Butcher", "food", 16.),
            ("seafood", "Fish market", "fish", 16.),
            ("deli", "Deli", "food", 16.),
            ("coffee", "Coffee shop", "coffee", 16.),
            ("tea", "Tea shop", "coffee", 16.),
            ("alcohol", "Liquor store", "wine", 15.6),
            ("wine", "Wine store", "wine", 16.),
        ],
    ),
    (
        Group::Stay,
        62.5,
        &[
            ("hotel", "Hotel", "bed", 14.8),
            ("hostel", "Hostel", "bed", 15.4),
            ("motel", "Motel", "bed", 15.),
            ("guest_house", "Guest house", "bed", 15.8),
            ("bed_and_breakfast", "Bed and breakfast", "bed", 15.8),
            ("chalet", "Cabin", "home", 15.4),
            ("apartment", "Vacation rental", "bed", 16.4),
        ],
    ),
    (
        Group::Service,
        63.,
        &[
            ("townhall", "City hall", "bank", 14.2),
            ("courthouse", "Courthouse", "bank", 14.8),
            ("police", "Police", "shield", 14.8),
            ("fire_station", "Fire station", "fire", 14.8),
            ("embassy", "Embassy", "flag", 15.8),
            ("post_office", "Post office", "mail", 15.2),
            ("bank", "Bank", "banknote", 15.8),
            ("bureau_de_change", "Currency exchange", "banknote", 16.6),
            ("fuel", "Gas station", "fuel", 14.6),
            ("car_wash", "Car wash", "car", 16.),
            ("car_repair", "Auto repair", "tools", 16.),
            ("car_rental", "Car rental", "car", 15.8),
            ("lighthouse", "Lighthouse", "sun", 13.),
            ("coworking_space", "Coworking space", "work", 16.),
            ("conference_centre", "Conference center", "people", 15.),
            ("social_facility", "Social services", "people", 16.4),
            ("social_centre", "Community center", "people", 16.),
            ("prison", "Prison", "lock", 14.5),
        ],
    ),
    (
        Group::Shop,
        64.,
        &[
            ("clothes", "Clothing store", "clothes", 16.2),
            ("shoes", "Shoe store", "shoes", 16.2),
            ("fashion", "Clothing store", "clothes", 16.4),
            ("bag", "Bag store", "suitcase", 16.4),
            ("jewelry", "Jeweler", "star", 16.4),
            ("optician", "Optician", "glasses", 16.2),
            ("hairdresser", "Hair salon", "cut", 16.4),
            ("beauty", "Beauty salon", "hand", 16.6),
            ("cosmetics", "Cosmetics store", "store", 16.4),
            ("perfumery", "Cosmetics store", "store", 16.4),
            ("massage", "Massage", "hand", 16.6),
            ("tattoo", "Tattoo studio", "art", 16.6),
            ("chemist", "Drugstore", "bath", 16.),
            ("books", "Bookstore", "book", 15.8),
            ("stationery", "Stationery store", "edit", 16.4),
            ("newsagent", "Newsstand", "newspaper", 16.4),
            ("kiosk", "Kiosk", "newspaper", 16.2),
            ("tobacco", "Tobacco shop", "store", 16.6),
            ("electronics", "Electronics store", "tv", 15.8),
            ("computer", "Computer store", "computer", 16.),
            ("mobile_phone", "Phone store", "phone", 16.2),
            ("hifi", "Audio store", "headphones", 16.2),
            ("music", "Music store", "music", 16.2),
            ("musical_instrument", "Music store", "guitar", 16.2),
            ("furniture", "Furniture store", "sofa", 15.4),
            ("interior_decoration", "Home goods store", "sofa", 16.2),
            ("houseware", "Home goods store", "sofa", 16.2),
            ("kitchen", "Kitchen store", "cooking", 16.2),
            ("doityourself", "Hardware store", "tools", 15.4),
            ("hardware", "Hardware store", "tools", 15.8),
            ("paint", "Paint store", "paint-roller", 16.2),
            ("garden_centre", "Garden center", "plant", 15.),
            ("florist", "Florist", "flower", 16.),
            ("toys", "Toy store", "game", 16.),
            ("games", "Game store", "game", 16.2),
            ("sports", "Sporting goods store", "ball", 15.8),
            ("outdoor", "Outdoor store", "backpack", 16.),
            ("bicycle", "Bike shop", "bike", 15.8),
            ("car", "Car dealership", "car", 15.6),
            ("motorcycle", "Motorcycle dealership", "bike", 16.),
            ("car_parts", "Auto parts store", "car", 16.),
            ("pet", "Pet store", "paw", 16.),
            ("gift", "Gift shop", "gift", 16.4),
            ("second_hand", "Thrift store", "clothes", 16.2),
            ("charity", "Thrift store", "clothes", 16.2),
            ("antiques", "Antique store", "hourglass", 16.4),
            ("art", "Art store", "art", 16.4),
            ("laundry", "Laundry", "laundry", 16.4),
            ("dry_cleaning", "Dry cleaner", "laundry", 16.4),
            ("tailor", "Tailor", "cut", 16.6),
            ("copyshop", "Print shop", "printer", 16.4),
            ("travel_agency", "Travel agency", "plane", 16.4),
            ("variety_store", "Discount store", "store", 16.),
            ("photo", "Camera store", "camera", 16.4),
            ("lottery", "Lottery retailer", "ticket", 16.8),
        ],
    ),
    (
        Group::Transport,
        65.,
        &[
            ("subway_entrance", "Subway entrance", "train", 15.8),
            ("tram_stop", "Tram stop", "train", 15.4),
            ("halt", "Station", "train", 13.),
            ("bus_stop", "Bus stop", "bus", 15.8),
            ("taxi", "Taxi stand", "car", 16.4),
            ("parking", "Parking", "parking", 16.),
            ("bicycle_rental", "Bike rental", "bike", 16.4),
            ("car_sharing", "Car sharing", "car", 16.6),
            ("charging_station", "Charging station", "plug", 16.),
        ],
    ),
    (
        Group::Nature,
        66.,
        &[
            ("playground", "Playground", "ball", 15.6),
            ("fountain", "Fountain", "water", 16.4),
            ("artwork", "Artwork", "art", 16.6),
            ("memorial", "Memorial", "monument", 16.6),
        ],
    ),
];

/// These are everywhere.
const SMALL: [(Group, Row); 15] = [
    (Group::Service, ("toilets", "Restroom", "toilets", 16.4)),
    (Group::Service, ("atm", "ATM", "banknote", 17.)),
    (Group::Service, ("post_box", "Mailbox", "mail", 17.)),
    (Group::Service, ("parcel_locker", "Parcel locker", "package", 17.)),
    (Group::Service, ("recycling", "Recycling", "refresh", 17.)),
    (Group::Service, ("information", "Information", "info", 17.2)),
    (Group::Service, ("waste_basket", "Trash can", "bin", 18.)),
    (Group::Service, ("telephone", "Payphone", "phone", 17.5)),
    (Group::Health, ("defibrillator", "Defibrillator", "heart", 17.)),
    (Group::Transport, ("bicycle_parking", "Bike parking", "bike", 17.4)),
    (Group::Transport, ("parking_entrance", "Parking entrance", "parking", 17.)),
    (Group::Nature, ("drinking_water", "Drinking water", "water", 17.)),
    (Group::Nature, ("bench", "Bench", "bench", 17.6)),
    (Group::Nature, ("picnic_table", "Picnic table", "basket", 17.4)),
    (Group::Nature, ("shelter", "Shelter", "home", 17.)),
];

/// `None` if nobody looks for it, such as a railway switch or an administrative area.
pub(crate) fn sort(kind: &str) -> Option<Sort> {
    if let Some(small) = SMALL.iter().position(|(_, (word, ..))| *word == kind) {
        let (group, (_, label, icon, from)) = SMALL[small];
        return Some(Sort { label, icon, group, from, rank: 80. + small as f32 / 100., is_small: true });
    }
    SORTS.iter().find_map(|(group, rank, rows)| {
        let (_, label, icon, from) = rows.iter().find(|(word, ..)| *word == kind)?;
        Some(Sort { label, icon, group: *group, from: *from, rank: *rank, is_small: false })
    })
}

/// The group and icon for a kind that is written in words, such as "Japanese restaurant" or "Clothing store". The last
/// word that is known decides.
pub fn symbol(kind: &str) -> Option<(Group, &'static str)> {
    let kind = kind.to_lowercase();
    let rows = || SORTS.iter().flat_map(|(group, _, rows)| rows.iter().map(move |row| (*group, row)));
    let is_called = |words: &str| {
        rows().find(|(_, (key, label, ..))| label.to_lowercase() == words || key.replace('_', " ") == words)
    };
    let known = is_called(&kind).or_else(|| kind.rsplit([' ', '-']).find_map(is_called));
    let known = known.map(|(group, (_, _, icon, _))| (group, *icon));
    known.or_else(|| kind.ends_with("store").then_some((Group::Shop, "store")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_there() {
        let all = SORTS.iter().flat_map(|(_, _, rows)| rows.iter()).chain(SMALL.iter().map(|(_, row)| row));
        for (kind, _, icon, _) in all {
            assert!(hub_icons::find(icon).is_some(), "{kind} has no icon {icon}");
        }
        assert_eq!(sort("cafe").unwrap().label, "Café");
        assert_eq!(sort("railway_crossing"), None);
    }

    #[test]
    fn words_have_an_icon_too() {
        assert_eq!(symbol("Colombian restaurant"), Some((Group::Food, "food")));
        assert_eq!(symbol("Art museum"), Some((Group::Culture, "museum")));
        assert_eq!(symbol("Bus station"), Some((Group::Transport, "bus")));
        assert_eq!(symbol("Eyewear store"), Some((Group::Shop, "store")));
        assert_eq!(symbol("Street"), None);
    }
}
