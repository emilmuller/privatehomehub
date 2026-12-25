//! `homehub-diagrams`, which draws diagrams for the app.

use std::io::{self, BufReader};

fn main() -> io::Result<()> {
    hub_diagrams::serve(BufReader::new(io::stdin()), io::stdout())
}
