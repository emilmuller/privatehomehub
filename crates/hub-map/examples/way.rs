//! Finds the way from one place to another: `cargo run -p hub-map --features read --example way -- <folder with pieces>
//! 59.913,10.752 59.94,10.70 walk`

use std::{fs, time::Instant};

use hub_map::{Map, Pack, Piece, Spot, Way, needed, route};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [folder, from, to, way] = arguments.as_slice() else { panic!("which folder, from where, to where, and how?") };
    let spot = |text: &str| {
        let (latitude, longitude) = text.split_once(',').expect("two numbers");
        Spot { latitude: latitude.parse().unwrap(), longitude: longitude.parse().unwrap() }
    };
    let (from, to) = (spot(from), spot(to));
    let way = match way.as_str() {
        "walk" => Way::Walk,
        "bike" => Way::Bike,
        _ => Way::Drive,
    };
    let map = Map::default();
    for Piece { level, x, y } in needed(from, to, way).expect("not too far") {
        match fs::read(format!("{folder}/{level}-{x}-{y}.map")) {
            Ok(pack) => map.add(Piece { level, x, y }, Pack::open(pack.into()).unwrap(), usize::MAX),
            Err(_) => println!("{level}-{x}-{y} is not there"),
        }
    }
    let start = Instant::now();
    let Some(route) = route(&map, from, to, way) else { return println!("no way in {:?}", start.elapsed()) };
    println!("{:.1} km in {:.0} min, found in {:?}", route.metres / 1000., route.seconds / 60., start.elapsed());
    for step in route.steps {
        println!("{:>7.0} m  {:?}  {}", step.metres, step.turn, step.street);
    }
}
