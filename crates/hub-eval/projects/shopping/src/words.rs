//! How things are written for people.

/// Such as `Milk` or `2 × milk`.
pub fn with_amount(name: &str, amount: u32) -> String {
    if amount == 1 { capital(name) } else { format!("{amount} × {name}") }
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}
