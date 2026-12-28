//! What people, the assistant and the hub did, in sentences.

use hub_protocol::{
    Person,
    activity::{Item, State},
    changes::{Change, ChangedThing, Field, How, Said},
};
use hub_words::{Region, many, shortened};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::kinds::kind_in_words;

/// What it does, waits for or why it failed, and when it goes on. Nothing for what is simply done.
pub fn status(item: &Item, now: &ZonedDateTime, region: &Region) -> Option<String> {
    let words = match item.state {
        State::Done => return None,
        State::Running => "Running",
        State::Waiting => "Waiting",
        State::Failed => "Failed",
    };
    let words = item.status.as_deref().unwrap_or(words).trim_end_matches('.');
    let next = item.next_at.filter(|at| *at > now.timestamp()).map(|at| {
        let at = at.to_zoned_datetime(now.time_zone().clone());
        let time = region.time(at.time());
        let when = if at.date() == now.date() { time } else { format!("{time} on {}", at.strftime("%-d %B")) };
        format!(". Tries again at {when}")
    });
    Some(format!("{words}{}", next.unwrap_or_default()))
}

/// Where something went, besides to those who run the models, and if the title does not say so already.
pub fn sent_somewhere(item: &Item) -> Option<String> {
    let is_known = |to: &str| item.title.contains(to) || item.models.iter().any(|made| made.by.provider == to);
    let mut places: Vec<&str> =
        item.sent.iter().flatten().map(|sent| sent.to.as_str()).filter(|to| !is_known(to)).collect();
    places.dedup();
    match places[..] {
        [] => None,
        [only] => Some(format!("Sent to {only}")),
        [first, ..] => Some(format!("Sent to {first} and {} more", places.len() - 1)),
    }
}

/// Somebody at home. Those who are gone have no name any more.
pub fn name_of(person: Option<&Person>, me: Option<Uuid>) -> &str {
    match person {
        Some(person) if Some(person.id) == me => "You",
        Some(person) => &person.name,
        None => "Someone",
    }
}

/// `Sorted new mail` as a sentence about the assistant or a person.
pub fn did(who: &str, title: &str) -> String {
    let mut title = title.chars();
    let first = title.next().map(|first| first.to_lowercase().to_string()).unwrap_or_default();
    format!("{who} {first}{}", title.as_str())
}

/// Whether it only says that something is done, which the title says already.
fn is_done(field: &Field) -> bool {
    field.name == "Completed"
}

/// What is different about something, in a few words each. Several in a row with the same name, such as the lines of a
/// page, have it only once.
pub fn told<'a>(fields: &'a [Field], region: &'a Region) -> impl Iterator<Item = String> + 'a {
    let mut before = None;
    fields.iter().filter(|field| !is_done(field)).map(move |field| {
        let is_more = before.replace(&field.name) == Some(&field.name);
        let told = field.told(region);
        let short = told.strip_prefix(&format!("{}: ", field.name)).filter(|_| is_more).map(str::to_owned);
        short.unwrap_or(told)
    })
}

/// Several photos that were put in order at once. Their name says how many of what, such as `3 screenshots`.
const PHOTOS: &str = "photos";

/// Such as `Anna moved the event Dentist` or `You completed 3 tasks`.
pub fn sentence(change: &Change, me: Option<Uuid>, assistant: &str) -> String {
    let who = match (&change.by, &change.home) {
        _ if change.by_assistant => assistant,
        (Some(by), _) => name_of(Some(by), me),
        (None, Some(home)) => home,
        (None, None) => name_of(None, me),
    };
    let things = &change.things;
    let all = things.len() + change.more;
    let Some(first) = things.first() else { return who.to_owned() };
    let is_same =
        |by: fn(&ChangedThing) -> String| change.more == 0 && things.iter().all(|thing| by(thing) == by(first));
    let is_completed = |thing: &ChangedThing| {
        let is_yes = |field: &Field| is_done(field) && field.became == Some(Said::Text("Yes".into()));
        thing.how == How::Changed && !thing.fields.is_empty() && thing.fields.iter().all(is_yes)
    };
    let how = match first.how {
        How::Changed if things.iter().all(is_completed) => "completed",
        How::Changed if first.kind == PHOTOS && first.fields.iter().any(|field| field.name == "Grouped") => "grouped",
        How::Changed if first.kind == PHOTOS => "moved",
        _ if !is_same(|thing| format!("{:?}", thing.how)) && first.how == How::Changed => "changed",
        How::Added => "added",
        How::Changed => "changed",
        How::Deleted => "deleted",
    };
    let kind = &kind_in_words(&first.kind).to_lowercase();
    // What somebody wrote has no name but its words, and those would run into the sentence.
    let name = match first.kind.as_str() {
        "memo" | "post" | "comment" | "note" if !first.name.is_empty() => format!("“{}”", shortened(&first.name, 80)),
        _ => first.name.clone(),
    };
    let what = match (all, name.as_str()) {
        (1, "") => format!("the {kind}"),
        // Everybody knows who that is.
        (1, name) if kind == "person" && first.how == How::Changed => format!("the details of {name}"),
        (1, name) if kind == "person" || kind == PHOTOS => name.to_owned(),
        (1, name) => format!("the {kind} {name}"),
        _ if is_same(|thing| thing.kind.clone()) => many(all, kind, &several(kind)),
        (_, name) => format!("the {kind} {name} and {} more", all - 1),
    };
    format!("{who} {how} {what}")
}

/// Such as `entries` for `entry`.
fn several(kind: &str) -> String {
    match kind.strip_suffix('y') {
        _ if kind == "person" => "people".into(),
        _ if kind == "instructions" => kind.into(),
        Some(rest) if !rest.ends_with(['a', 'e', 'o', 'u']) => format!("{rest}ies"),
        _ if kind.ends_with(['s', 'x']) || kind.ends_with("ch") => format!("{kind}es"),
        _ => format!("{kind}s"),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::Audience;
    use jiff::Timestamp;

    use super::*;

    fn thing(kind: &str, name: &str, how: How) -> ChangedThing {
        ChangedThing { id: None, kind: kind.into(), name: name.into(), how, fields: vec![] }
    }

    fn change(things: Vec<ChangedThing>) -> Change {
        Change {
            id: Uuid::nil(),
            at: Timestamp::UNIX_EPOCH,
            by: Some(Person { id: Uuid::nil(), name: "Anna".into() }),
            by_assistant: false,
            home: None,
            audience: Audience::Home,
            things,
            more: 0,
            undone: None,
            can_undo: true,
        }
    }

    #[test]
    fn a_name_is_said_once() {
        let field =
            |name: &str, text: &str| Field { name: name.into(), was: None, became: Some(Said::Text(text.into())) };
        let fields = [field("Text", "Look for days with little time"), field("Text", "Check the weather")];
        let fields = [&fields[..], &[field("Completed", "Yes"), field("Reason", "Learned while planning")]].concat();
        let region = Region::from_locale("nb-NO");
        assert_eq!(
            told(&fields, &region).collect::<Vec<_>>(),
            ["Text: Look for days with little time", "Check the weather", "Reason: Learned while planning"]
        );
    }

    #[test]
    fn it_is_said_the_way_people_say_it() {
        let said = |change: &Change| sentence(change, None, "The assistant").to_string();
        let mut one = change(vec![thing("event", "Dentist", How::Added)]);
        assert_eq!(said(&one), "Anna added the event Dentist");
        assert_eq!(sentence(&one, Some(Uuid::nil()), ""), "You added the event Dentist");
        one.by_assistant = true;
        assert_eq!(said(&one), "The assistant added the event Dentist");
        let done = Field { name: "Completed".into(), was: None, became: Some(Said::Text("Yes".into())) };
        let task = ChangedThing { fields: vec![done], ..thing("task", "Milk", How::Changed) };
        assert_eq!(said(&change(vec![task.clone()])), "Anna completed the task Milk");
        assert_eq!(said(&change(vec![task.clone(), task])), "Anna completed 2 tasks");
        let list = [thing("list", "Groceries", How::Deleted), thing("task", "Milk", How::Deleted)];
        assert_eq!(said(&change(list.to_vec())), "Anna deleted the list Groceries and 1 more");
        assert_eq!(said(&change(vec![thing("person", "Leo", How::Changed)])), "Anna changed the details of Leo");
        assert_eq!(said(&change(vec![thing("app menu", "", How::Changed)])), "Anna changed the app menu");
        assert_eq!(said(&change(vec![thing("wiki", "Boiler", How::Changed)])), "Anna changed the wiki page Boiler");
        let grouped =
            Field { name: "Grouped".into(), was: None, became: Some(Said::Text("Behind the original".into())) };
        let copies = ChangedThing { fields: vec![grouped], ..thing("photos", "3 duplicate photos", How::Changed) };
        assert_eq!(said(&change(vec![copies])), "Anna grouped 3 duplicate photos");
        assert_eq!(said(&change(vec![thing("photos", "1 screenshot", How::Changed)])), "Anna moved 1 screenshot");
        let memo = thing("memo", "Kari has the key", How::Deleted);
        assert_eq!(said(&change(vec![memo.clone()])), "Anna deleted the memory “Kari has the key”");
        let chat = [thing("chat", "Cabin", How::Deleted), memo];
        assert_eq!(said(&change(chat.to_vec())), "Anna deleted the chat Cabin and 1 more");
        let pages = [thing("wiki", "Boiler", How::Added), thing("wiki", "Paint", How::Added)];
        assert_eq!(said(&change(pages.to_vec())), "Anna added 2 wiki pages");
        let instructions =
            [thing("instructions", "General", How::Changed), thing("instructions", "Mail", How::Changed)];
        assert_eq!(said(&change(instructions.to_vec())), "Anna changed 2 instructions");
        assert_eq!(said(&change(vec![thing("skill", "PDF", How::Changed)])), "Anna changed the skill PDF");
        let theirs =
            Change { by: None, home: Some("The Hansens".into()), ..change(vec![thing("event", "Hike", How::Added)]) };
        assert_eq!(said(&theirs), "The Hansens added the event Hike");
        let cabin = Change { by: None, ..change(vec![thing("wiki", "Cabin", How::Changed)]) };
        assert_eq!(said(&cabin), "Someone changed the wiki page Cabin");
        assert_eq!(
            did("You", "Shared the album Summer with The Hansens"),
            "You shared the album Summer with The Hansens"
        );
    }
}
