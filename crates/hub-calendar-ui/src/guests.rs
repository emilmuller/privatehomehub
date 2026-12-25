//! Contacts at events, beside the people at home. Everyone at home knows each other, but a contact may be for fewer people
//! than the event. So each of them says who can see them.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, SharedString, Stateful, component::tooltip::Tooltip, div, px};
use hub_app::{Go, Reference, seen_by, seen_by_icon, seen_by_whom, who_can_see};
use hub_client::protocol::{
    Audience,
    calendar::{Calendar, Guest},
};
use hub_ui::{ActiveStyle, Avatar, Notice, StyledText, Tone};

/// The picture, the name and who can see them. What a click does is up to whoever draws it.
pub fn chip(guest: &Guest, face: f32, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let seen_by = format!("Visible to: {}", seen_by_whom(guest.audience, cx));
    let icon = seen_by_icon(guest.audience).size(px(13.)).text_color(style.colors.text_secondary);
    div()
        .id(SharedString::from(format!("guest-{}", guest.contact)))
        .flex()
        .items_center()
        .rounded_full()
        .text_body(&style)
        .child(Avatar::new(guest.name.clone()).of(guest.contact).size(px(face)))
        .child(guest.name.clone())
        .child(icon)
        .tooltip(move |window, cx| Tooltip::new(seen_by.clone()).build(window, cx))
}

/// Opens the contact, if the app can.
pub fn way_to(guest: &Guest, cx: &App) -> Option<Go> {
    let (source, kind) = ("home".into(), "contact".into());
    Reference { source, id: guest.contact, kind, part: None, at: None, audience: guest.audience }.way(cx)
}

/// What somebody should know before they save an event in this calendar: who of those who see it does not see everybody in
/// it, and whom the title gives away.
pub fn hints(guests: &[Guest], title: &str, calendar: Option<&Calendar>, cx: &App) -> Vec<AnyElement> {
    let Some(calendar) = calendar else { return Vec::new() };
    let style = cx.style();
    let (named, hidden): (Vec<&Guest>, Vec<&Guest>) =
        hidden(guests, calendar.audience).into_iter().partition(|guest| given_away(title, &guest.name).is_some());
    let mut hints: Vec<AnyElement> = Vec::new();
    if let Some(name) = named.first().and_then(|guest| given_away(title, &guest.name)) {
        let whom = match calendar.audience {
            Audience::Home => "Everyone at home".into(),
            audience => seen_by(audience, cx),
        };
        let words = format!("{whom} can read “{name}” in the title.");
        let more = "Choose a private calendar or change the title to keep this contact private.";
        hints.push(Notice::new(Tone::Caution, words).text(more).into_any_element());
    }
    let mut audiences: Vec<Audience> = Vec::new();
    for guest in &hidden {
        if !audiences.contains(&guest.audience) {
            audiences.push(guest.audience);
        }
    }
    hints.extend(audiences.into_iter().map(|audience| {
        let names: Vec<&str> =
            hidden.iter().filter(|guest| guest.audience == audience).map(|guest| guest.name.as_str()).collect();
        let what = match names[..] {
            [name] => format!("that {name} is attending"),
            _ => format!("that {} are attending", listed(&names)),
        };
        div().text_caption(&style).child(who_can_see(audience, &what, cx)).into_any_element()
    }));
    hints
}

/// Those whom not everyone who can see the event can see.
fn hidden(guests: &[Guest], event: Audience) -> Vec<&Guest> {
    guests.iter().filter(|guest| !event.is_within(guest.audience)).collect()
}

/// The part of a name that stands in a title.
fn given_away<'a>(title: &str, name: &'a str) -> Option<&'a str> {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric()).map(str::to_owned).collect()
    };
    let (title, all) = (words(title), words(name));
    let first = name.split_whitespace().next()?;
    match title.windows(all.len()).any(|part| part == all) {
        true => Some(name),
        false => title.contains(&first.to_lowercase()).then_some(first),
    }
}

/// `Kari`, `Kari and Ola`, `Kari, Ola and Per`.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).into(),
        [before @ .., last] => format!("{} and {last}", before.join(", ")),
    }
}

/// Who is in an event, as short as it fits into a line.
pub fn in_short<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.collect();
    match names.len() {
        0..=2 => listed(&names),
        count => format!("{count} people"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_can_give_somebody_away() {
        assert_eq!(given_away("Lunch with Maja", "Maja Strand"), Some("Maja"));
        assert_eq!(given_away("Maja Strand's party", "Maja Strand"), Some("Maja Strand"));
        assert_eq!(given_away("Annual meeting", "Ann Lee"), None);
        assert_eq!(given_away("Lunch", ""), None);
    }

    #[test]
    fn only_those_whom_others_do_not_see_are_hidden() {
        let circle = Audience::Circle(uuid::Uuid::from_u128(1));
        let guest = |name: &str, audience| Guest { contact: uuid::Uuid::from_u128(2), name: name.into(), audience };
        let all = [guest("Kari", Audience::Home), guest("Maja", Audience::Private), guest("Per", circle)];
        let names = |event| hidden(&all, event).iter().map(|guest| guest.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(Audience::Home), ["Maja", "Per"]);
        assert_eq!(names(circle), ["Maja"]);
        assert!(names(Audience::Private).is_empty());
    }

    #[test]
    fn names_as_people_write_them() {
        assert_eq!(in_short(["Kari", "Ola"].into_iter()), "Kari and Ola");
        assert_eq!(in_short(["Kari", "Ola", "Per"].into_iter()), "3 people");
        assert_eq!(listed(&["Kari", "Ola", "Per"]), "Kari, Ola and Per");
    }
}
