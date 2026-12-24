//! Øre as people write them.

/// Such as `50` or `49.90`.
pub fn read(text: &str) -> Option<i64> {
    let (kroner, øre) = text.split_once(['.', ',']).unwrap_or((text, "00"));
    if øre.len() != 2 || ![kroner, øre].iter().all(|part| part.bytes().all(|letter| letter.is_ascii_digit())) {
        return None;
    }
    Some(kroner.parse::<i64>().ok()? * 100 + øre.parse::<i64>().ok()?)
}

pub fn write(øre: i64, comma: char) -> String {
    format!("{}{comma}{:02}", øre / 100, øre % 100)
}
