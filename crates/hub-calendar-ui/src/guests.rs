//! Contacts at events, beside the people at home. Everyone at home knows each other, but a contact may be for fewer people
//! than the event. So each of them says who can see them.

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Div, Hsla, Role, SharedString, Stateful, component::tooltip::Tooltip, div, px,
};
use hub_app::{Account, Go, Reference, did_not_work, online, seen_by, seen_by_icon, seen_by_whom, who_can_see};
use hub_client::protocol::{
    Audience,
    calendar::{Calendar, Guest, Reply},
    mail::{EventGuest, News},
};
use hub_ui::{ActiveStyle, Avatar, Button, Icon, Kind, Notice, Picked, StyledText, Tone, close_dialog, menu};
use uuid::Uuid;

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

/// A guest in the closer look at an event, with what they said. `known` is what the hub has from their emails. Somebody who
/// can change the `event` can also say it for them.
pub fn row(guest: &Guest, known: Option<&EventGuest>, event: Option<Uuid>, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let mark = guest.reply.and_then(|reply| mark_of(reply, cx)).map(|(icon, color)| {
        div()
            .absolute()
            .right(px(-4.))
            .bottom(px(-3.))
            .size(px(15.))
            .rounded_full()
            .bg(c.on_pane(c.card))
            .flex()
            .items_center()
            .justify_center()
            .child(icon.size(px(12.)).text_color(color))
    });
    let face = Avatar::new(guest.name.clone()).of(guest.contact).size(px(28.));
    let face = div().relative().flex_none().child(face).children(mark);
    let more = known.and_then(|known| match known.news.filter(|_| known.is_on_its_way) {
        Some(News::Invite) => Some("Sending the invitation…".to_owned()),
        Some(News::Update) => Some("Sending an update…".to_owned()),
        Some(News::Cancel) => Some("Sending a cancellation…".to_owned()),
        None => (!known.words.trim().is_empty()).then(|| format!("“{}”", known.words.trim())),
    });
    let seen_by = format!("Visible to: {}", seen_by_whom(guest.audience, cx));
    let seen_by_icon = seen_by_icon(guest.audience).size(px(13.)).text_color(c.text_secondary);
    let seen_by_icon = div()
        .id("seen-by")
        .flex_none()
        .child(seen_by_icon)
        .tooltip(move |window, cx| Tooltip::new(seen_by.clone()).build(window, cx));
    let name = div().flex().items_center().gap(px(6.)).child(div().truncate().child(guest.name.clone()));
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(name.child(seen_by_icon))
        .children(more.map(|more| div().text_caption(&style).child(more)));
    let id = SharedString::from(format!("guest-{}", guest.contact));
    let who = div()
        .id(id)
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(10.))
        .ml(px(-6.))
        .px(px(6.))
        .py(px(5.))
        .rounded(style.metrics.control_radius)
        .child(face)
        .child(words);
    let who = match way_to(guest, cx) {
        Some(way) => {
            who.role(Role::Button).aria_label(guest.name.clone()).hover(|this| this.bg(c.subtle_hover)).on_click(
                move |_, window, cx| {
                    close_dialog(window, cx);
                    way(window, cx);
                },
            )
        }
        None => who,
    };
    let said = guest.reply.map(said);
    let said = match event {
        Some(event) => Some(say_for(guest, event, said).into_any_element()),
        None => said.map(|said| div().flex_none().text_caption(&style).child(said).into_any_element()),
    };
    div().flex().items_center().gap(px(8.)).child(who).children(said).into_any_element()
}

fn said(reply: Reply) -> &'static str {
    match reply {
        Reply::Yes => "Coming",
        Reply::Maybe => "Might come",
        Reply::No => "Can't come",
        Reply::Waiting => "No reply yet",
    }
}

fn mark_of(reply: Reply, cx: &App) -> Option<(Icon, Hsla)> {
    let c = &cx.style().colors;
    match reply {
        Reply::Yes => Some((Icon::Check, c.added)),
        Reply::Maybe => Some((Icon::Named("minus"), c.waiting_text)),
        Reply::No => Some((Icon::Close, c.critical)),
        Reply::Waiting => None,
    }
}

/// What a guest said, to change it for somebody who has told it on the phone.
fn say_for(guest: &Guest, event: Uuid, now: Option<&'static str>) -> impl IntoElement + use<> {
    const REPLIES: [Reply; 4] = [Reply::Yes, Reply::Maybe, Reply::No, Reply::Waiting];
    let (contact, name) = (guest.contact, guest.name.clone());
    let id = SharedString::from(format!("said-{contact}"));
    let button = match now {
        Some(now) => Button::new(id, now).kind(Kind::Subtle).small().opens_menu(),
        None => Button::icon_only(id, Icon::More, format!("Set reply of {name}")).kind(Kind::Subtle).small(),
    };
    let options = REPLIES.map(|reply| {
        let option = Picked::from(said(reply)).chosen(guest.reply == Some(reply));
        if reply == Reply::Yes { option.heading(format!("Reply of {name}")) } else { option }
    });
    menu(SharedString::from(format!("say-{contact}")), button, Anchor::TopRight, options.into(), move |index, _, cx| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.say_guest_reply(event, contact, REPLIES[index]).await });
        cx.spawn(async move |cx| {
            if let Err(error) = answer.await {
                cx.update(|cx| did_not_work("Couldn't save the reply.", &error, cx));
            }
        })
        .detach();
    })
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
pub fn listed(names: &[impl AsRef<str>]) -> String {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    match &names[..] {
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
        let guest = |name: &str, audience| Guest::new(uuid::Uuid::from_u128(2), name, audience);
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
        assert_eq!(listed(&[] as &[&str]), "");
    }
}
