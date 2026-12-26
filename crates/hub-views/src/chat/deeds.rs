//! What can be done with a chat, in the order of a menu.

use hub_messenger::{ChatKind, ChatView};
use hub_protocol::{
    HubKey,
    chats::{ChatOptions, Mute},
};
use hub_words::Region;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};

use super::{first_name, others};

/// Over the choices of [`Quiet`].
pub const MUTE: &str = "Mute notifications";

pub const LEAVE: &str = "The others will see that you left. You can still read old messages, and someone in the chat \
     has to add you to join again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    /// Shows who is in it.
    Details,
    AddPeople,
    /// Its name and its picture.
    Describe,
    /// Lets the assistant of the only home in it in, or sends it away.
    WithAi(HubKey, bool),
    /// Shows the assistants of several homes, where each has a switch of its own.
    Assistants,
    Pin(bool),
    Unmute,
    Mute(Quiet),
    Leave,
}

/// For how long nothing is said about new messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quiet {
    EightHours,
    OneWeek,
    Always,
}

impl Quiet {
    pub const ALL: [Self; 3] = [Self::EightHours, Self::OneWeek, Self::Always];

    pub fn name(self) -> &'static str {
        match self {
            Self::EightHours => "For 8 hours",
            Self::OneWeek => "For 1 week",
            Self::Always => "Always",
        }
    }

    fn from(self, now: Timestamp) -> Mute {
        let hours = |hours| Mute::Until(now + SignedDuration::from_hours(hours));
        match self {
            Self::EightHours => hours(8),
            Self::OneWeek => hours(7 * 24),
            Self::Always => Mute::Always,
        }
    }
}

impl Deed {
    /// `ai` is what the home calls its assistant.
    pub fn name(self, chat: &ChatView, ai: &str) -> String {
        match self {
            Self::Details if chat.kind == ChatKind::Direct => "Contact info".into(),
            Self::Details => "Members".into(),
            Self::AddPeople => "Add people".into(),
            Self::Describe => "Edit name and picture".into(),
            Self::WithAi(_, true) => format!("Add {ai}"),
            Self::WithAi(_, false) => format!("Remove {ai}"),
            Self::Assistants => "Assistants".into(),
            Self::Pin(true) => "Pin to top".into(),
            Self::Pin(false) => "Unpin".into(),
            Self::Unmute => "Unmute notifications".into(),
            Self::Mute(quiet) => quiet.name().into(),
            Self::Leave => "Leave chat".into(),
        }
    }

    /// What it makes of the choices that somebody has made for the chat, if it is about these.
    pub fn with(self, options: ChatOptions, now: Timestamp) -> Option<ChatOptions> {
        match self {
            Self::Pin(pinned) => Some(ChatOptions { pinned, ..options }),
            Self::Unmute => Some(ChatOptions { mute: None, ..options }),
            Self::Mute(quiet) => Some(ChatOptions { mute: Some(quiet.from(now)), ..options }),
            _ => None,
        }
    }
}

/// `of_a_group` is for the chat of a group at home. The people of that home look after the group, and not after the
/// chat.
pub fn deeds(chat: &ChatView, of_a_group: bool, now: Timestamp) -> Vec<Deed> {
    let mut all = vec![Deed::Details];
    if chat.gone {
        return all;
    }
    let is_group = chat.kind == ChatKind::Group && !of_a_group && chat.guest_of.is_none();
    if is_group && chat.can_be_changed() {
        all.extend([Deed::AddPeople, Deed::Describe]);
    }
    match chat.homes.as_slice() {
        // Removing it is always possible.
        [_] if !chat.can_be_changed() && !chat.has_ai() => {}
        [home] => all.push(Deed::WithAi(home.key, !chat.has_ai())),
        _ => all.push(Deed::Assistants),
    }
    all.push(Deed::Pin(!chat.options.pinned));
    if chat.options.is_muted(now) {
        all.push(Deed::Unmute);
    } else {
        all.extend(Quiet::ALL.map(Deed::Mute));
    }
    if is_group || chat.guest_of.is_some() {
        all.push(Deed::Leave);
    }
    all
}

/// Such as `Muted until 18:30`, or `Muted until Friday at 18:30` on another day. `None` if it isn't, or always.
pub fn muted_until(options: &ChatOptions, now: &ZonedDateTime, region: &Region) -> Option<String> {
    let Some(Mute::Until(end)) = options.mute.filter(|_| options.is_muted(now.timestamp())) else { return None };
    let end = now.time_zone().to_datetime(end);
    let time = region.time(end.time());
    Some(if end.date() == now.date() {
        format!("Muted until {time}")
    } else {
        format!("Muted until {} at {time}", end.strftime("%A"))
    })
}

/// Whether somebody named the group, instead of it being called after those in it.
pub fn has_own_title(chat: &ChatView) -> bool {
    let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
    chat.title != names.join(", ") && !names.is_empty()
}

#[cfg(test)]
mod tests {
    use hub_messenger::{HomeAi, HomeView};
    use jiff::civil::date;

    use super::*;
    use crate::chat::tests::{chat, key};

    fn home(number: u8, ai: HomeAi) -> HomeView {
        HomeView { key: key(number), name: "Home".into(), is_mine: number == 0, ai }
    }

    #[test]
    fn a_group_can_be_changed_and_left_by_those_in_it() {
        let mut group = ChatView { homes: vec![home(0, HomeAi::Not)], ..chat(vec![]) };
        let now = Timestamp::UNIX_EPOCH;
        let quiet = Quiet::ALL.map(Deed::Mute);
        let all = |ends: &[Deed], begins: &[Deed]| [begins, &[Deed::Pin(true)], &quiet, ends].concat();
        let ai = Deed::WithAi(key(0), true);
        assert_eq!(
            deeds(&group, false, now),
            all(&[Deed::Leave], &[Deed::Details, Deed::AddPeople, Deed::Describe, ai])
        );
        assert_eq!(deeds(&group, true, now), all(&[], &[Deed::Details, ai]), "the group at home is changed instead");
        group.homes.push(home(1, HomeAi::Not));
        assert!(deeds(&group, false, now).contains(&Deed::Assistants), "whose is a choice of its own");
        group.kind = ChatKind::Direct;
        assert_eq!(deeds(&group, false, now), all(&[], &[Deed::Details, Deed::Assistants]));
        assert_eq!(Deed::Details.name(&group, "Hubert"), "Contact info");
        group.gone = true;
        assert_eq!(deeds(&group, false, now), [Deed::Details], "there is nothing left to change");
    }

    #[test]
    fn muting_ends_by_itself() {
        let region = Region::from_locale("nb-NO");
        let now = date(2026, 12, 25).at(20, 0, 0, 0).in_tz("Europe/Oslo").unwrap();
        let muted = |quiet| Deed::Mute(quiet).with(ChatOptions::default(), now.timestamp()).unwrap();
        let words = |options: &ChatOptions| muted_until(options, &now, &region);
        assert_eq!(words(&muted(Quiet::EightHours)).as_deref(), Some("Muted until Saturday at 04:00"));
        assert_eq!(words(&muted(Quiet::Always)), None);
        let soon = now.timestamp() + SignedDuration::from_hours(1);
        assert_eq!(
            words(&ChatOptions { mute: Some(Mute::Until(soon)), ..ChatOptions::default() }).as_deref(),
            Some("Muted until 21:00")
        );
        let over = ChatOptions { mute: Some(Mute::Until(now.timestamp())), ..ChatOptions::default() };
        assert_eq!(words(&over), None);
        let chat = ChatView { options: muted(Quiet::Always), ..chat(vec![]) };
        assert!(deeds(&chat, false, now.timestamp()).contains(&Deed::Unmute));
        assert_eq!(Deed::Unmute.with(chat.options, now.timestamp()), Some(ChatOptions::default()));
    }
}
