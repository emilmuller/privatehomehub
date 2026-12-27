//! What kind of thing something is, in words.

use hub_protocol::notices::ThingKind;
use hub_words::capital;

/// What it is, for a label. The assistant gives its tables names such as `school_trips`.
pub fn kind_in_words(kind: &str) -> String {
    match kind {
        "mail" => "Email".into(),
        "memo" => "Memory".into(),
        "paper" => "Document".into(),
        "wiki" => "Wiki page".into(),
        "to_dos" => "To-do".into(),
        kind => capital(&kind.replace('_', " ")),
    }
}

/// What it is in, such as a calendar or a list. A row also says which table it is from, and that is its kind already.
pub fn places_in_words<'a>(kind: &str, within: &'a str) -> impl Iterator<Item = &'a str> {
    let kind = kind.replace('_', " ");
    within.split(", ").filter(move |one| !one.is_empty() && !one.eq_ignore_ascii_case(&kind))
}

/// What a task is about, in a sentence.
pub fn source_in_words(kind: ThingKind) -> &'static str {
    match kind {
        ThingKind::Mail => "the email",
        ThingKind::Paper => "the letter",
        ThingKind::Event => "the event",
        ThingKind::File => "the file",
        ThingKind::Conversation => "the message",
        ThingKind::Chat => "the chat",
        ThingKind::Person => "the page",
        ThingKind::Post => "the post",
        _ => "where it's from",
    }
}
