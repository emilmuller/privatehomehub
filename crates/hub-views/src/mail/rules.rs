//! Rules for mail, as sentences.

use hub_protocol::mail::Fits;

/// Which mail a rule is for, such as `from @shop.example, subject contains “sale”`.
pub fn fitting(fits: &Fits) -> String {
    let any = |all: &[String]| match all {
        [first @ .., last] if !first.is_empty() => format!("{} or {last}", first.join(", ")),
        all => all.join(", "),
    };
    let quoted = |all: &[String]| any(&all.iter().map(|one| format!("“{one}”")).collect::<Vec<_>>());
    let mut parts = vec![];
    if !fits.from.is_empty() {
        parts.push(format!("from {}", any(&fits.from)));
    }
    if fits.from_stranger == Some(true) {
        parts.push("from someone new".into());
    }
    if !fits.to.is_empty() {
        parts.push(format!("to {}", any(&fits.to)));
    }
    if !fits.subject.is_empty() {
        parts.push(format!("subject contains {}", quoted(&fits.subject)));
    }
    if !fits.words.is_empty() {
        parts.push(format!("contains {}", quoted(&fits.words)));
    }
    match fits.has_files {
        Some(true) => parts.push("has attachments".into()),
        Some(false) => parts.push("has no attachments".into()),
        None => {}
    }
    if !fits.about.trim().is_empty() {
        parts.push(format!("is about “{}”", fits.about.trim()));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_read_like_sentences() {
        let fits = Fits {
            from: vec!["kari@x.example".into(), "@shop.example".into()],
            subject: vec!["sale".into()],
            has_files: Some(true),
            ..Fits::default()
        };
        assert_eq!(fitting(&fits), "from kari@x.example or @shop.example, subject contains “sale”, has attachments");
        let about = Fits { about: "invitations for the kids".into(), ..Fits::default() };
        assert_eq!(fitting(&about), "is about “invitations for the kids”");
    }
}
