//! Whom a call is with, and who wants to come in.

use hub_messenger::{Address, ChatKind, ChatView, MemberView, Reach};
use hub_protocol::chats::{Contact, GoingCall};
use uuid::Uuid;

use crate::chat::others;

/// Somebody at the other end of a call, or the group that it is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Other {
    pub name: String,
    pub person: Option<Uuid>,
    /// The chat and its name, if there are more people in it.
    pub group: Option<(Uuid, String)>,
    /// Came with a link and chose the name themselves.
    pub is_guest: bool,
}

impl Other {
    /// Whom a call is with. In a group that is whoever called, whose account is `by`.
    pub fn of(chat: &ChatView, by: Uuid, is_group: bool) -> Self {
        let other = others(chat).find(|member| member.address.mark() == by).or_else(|| others(chat).next());
        let other = other.map(Self::from).unwrap_or_default();
        if is_group { Self { group: Some((chat.id, chat.title.clone())), ..other } } else { other }
    }

    /// Somebody in a call. Guests choose their names themselves, so it says that they are guests.
    pub fn in_call(chat: Option<&ChatView>, account: Uuid, guest: Option<&str>) -> Self {
        if let Some(name) = guest {
            return Self { name: name.into(), is_guest: true, ..Self::default() };
        }
        let member = chat.and_then(|it| it.members.iter().find(|member| member.address.mark() == account));
        member.map(Self::from).unwrap_or_default()
    }

    /// Whom a call is with.
    pub fn title(&self) -> &str {
        self.group.as_ref().map_or(&self.name, |(_, title)| title)
    }

    /// Whose picture stands for the call: that of the group or of the person.
    pub fn face(&self) -> Option<Uuid> {
        self.group.as_ref().map(|(chat, _)| *chat).or(self.person)
    }

    /// What it says at their picture.
    pub fn label(&self) -> String {
        if self.is_guest { format!("{} (guest)", self.name) } else { self.name.clone() }
    }
}

impl From<&MemberView> for Other {
    fn from(member: &MemberView) -> Self {
        Self { name: member.name.clone(), person: member.person, ..Self::default() }
    }
}

/// Whether there is anybody in this chat to call. It takes the hub to tell them.
pub fn can_call(chat: &ChatView) -> bool {
    !chat.gone && chat.locked.is_none() && others(chat).any(|who| who.reach == Reach::Here)
}

/// Whether a meeting can begin in this chat, also while nobody else is in it. Others can come with a link.
pub fn can_meet(chat: &ChatView) -> bool {
    !chat.gone && chat.locked.is_none() && chat.kind == ChatKind::Group
}

/// How many people are in a call. Somebody can be there with two devices.
pub fn how_many(call: &GoingCall) -> usize {
    let mut people = call.people.clone();
    people.sort_unstable();
    people.dedup();
    people.len() + call.guests
}

/// Those who come to a meeting: these `people`, or everyone at home.
pub fn who_comes(contacts: &[Contact], me: Address, people: Option<&[Uuid]>) -> Vec<Address> {
    let comes = |contact: &&Contact| {
        let is_meant = match people {
            Some(people) => contact.person.is_some_and(|person| people.contains(&person)),
            None => contact.address.home == me.home,
        };
        is_meant && !contact.is_ai() && contact.identity.is_some() && contact.address != me
    };
    contacts.iter().filter(comes).map(|contact| contact.address).collect()
}

/// `Maria wants to join`, `Maria and Jonas want to join` or `Maria and 2 others want to join`.
pub fn who_wants_to_join(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("{one} wants to join"),
        [one, two] => format!("{one} and {two} want to join"),
        [one, more @ ..] => format!("{one} and {} others want to join", more.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_who_wants_to_join() {
        assert_eq!(who_wants_to_join(&["Maria"]), "Maria wants to join");
        assert_eq!(who_wants_to_join(&["Maria", "Jonas"]), "Maria and Jonas want to join");
        assert_eq!(who_wants_to_join(&["Maria", "Jonas", "Ada"]), "Maria and 2 others want to join");
    }

    #[test]
    fn guests_are_named_as_guests() {
        let guest = Other::in_call(None, Uuid::nil(), Some("Maria"));
        assert_eq!((guest.title(), guest.label().as_str()), ("Maria", "Maria (guest)"));
        let group = Other { group: Some((Uuid::nil(), "Family".into())), ..guest };
        assert_eq!((group.title(), group.face()), ("Family", Some(Uuid::nil())));
    }
}
