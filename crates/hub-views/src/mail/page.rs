//! An email the way its sender designed it, for something that shows web pages.

use base64::{Engine, prelude::BASE64_STANDARD as BASE64};

/// The whole page with everything in it. `html` names its pictures by their numbers. It reaches nowhere from there: nobody
/// learns that somebody has opened it.
pub fn with_pictures(html: &str, pictures: &[Vec<u8>]) -> String {
    let mut whole = String::from(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
         img-src data:; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\"><meta name=\"referrer\" \
         content=\"no-referrer\">",
    );
    let mut parts = html.split("picture:");
    whole.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let (number, rest) = part.split_at(part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len()));
        // The words of an email can say the same.
        let is_address = whole.ends_with("=\"") || whole.ends_with("url(");
        match number.parse::<usize>().ok().and_then(|number| pictures.get(number)).filter(|_| is_address) {
            // A browser looks at the picture itself to learn what kind it is.
            Some(picture) => whole += &format!("data:image/png;base64,{}", BASE64.encode(picture)),
            None => whole += &format!("picture:{number}"),
        }
        whole.push_str(rest);
    }
    whole
}

#[cfg(test)]
mod tests {
    use super::with_pictures;

    #[test]
    fn a_browser_gets_all_of_it_and_reaches_nowhere() {
        let whole = with_pictures(
            "<img src=\"picture:1\"><p style=\"background:url(picture:0)\">picture:1",
            &[vec![1], vec![2]],
        );
        assert!(whole.contains("base64,Ag==\"") && whole.contains("base64,AQ==)") && whole.ends_with(">picture:1"));
        assert!(whole.contains("default-src 'none'"));
    }
}
