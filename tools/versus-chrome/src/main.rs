//! One side of the comparison is a call of ours, the other one is Chrome's. Both send the same recording of somebody who
//! talks through the same bad network. See `README.md`.

mod av1;
mod film;
mod ours;
#[path = "../../../crates/hub-calls/src/sizing.rs"]
mod sizing;
mod weather;
mod wire;

use std::path::Path;

fn main() {
    // Such as RUST_LOG=hub_line=debug, to see what a line thinks.
    let wanted = tracing_subscriber::EnvFilter::from_default_env();
    tracing_subscriber::fmt().with_env_filter(wanted).without_time().with_ansi(false).init();
    let given: Vec<String> = std::env::args().skip(1).collect();
    let given: Vec<&str> = given.iter().map(String::as_str).collect();
    match given[..] {
        ["ours", weather, film, speech, results] => {
            ours::call(weather::named(weather), Path::new(film), Path::new(speech), Path::new(results));
        }
        ["wire", weather] => wire::run(weather::named(weather)),
        ["weathers"] => weather::ALL.iter().for_each(|(name, _)| println!("{name}")),
        _ => panic!("see README.md"),
    }
}
