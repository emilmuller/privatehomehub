//! What everybody in a chat agrees on. It is part of the group itself, so all devices always have the same version and
//! nobody outside can change it, not even the hub that passes it on.

use std::{collections::BTreeSet, fmt};

use hub_protocol::{
    Bytes, Circle, HubKey,
    chats::{Contact, NewChat, PublicIdentity},
    known::More,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Error, identity::Address};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatState {
    pub kind: ChatKind,
    /// Empty for a chat of two, and for a group that nobody has given a name.
    #[serde(default)]
    pub title: String,
    /// An emoji that stands for the group.
    #[serde(default)]
    pub emoji: String,
    /// A photo that stands for the group. There is only one of the two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<Photo>,
    pub members: Vec<Member>,
    /// AIs that come in once somebody of every home in the chat has agreed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<AskedAi>,
    /// With this, people without an account can ask to join the calls of the chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<MeetingLink>,
    /// The group at home whose chat this is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<HomeGroup>,
    /// When somebody last changed any of this. It tells which of two states is newer after the hub went back to a
    /// backup.
    #[serde(default)]
    pub changed: Timestamp,
    /// Names of features that change who may do what in the group. An app that does not know one of them still follows the
    /// chat, but it cannot judge what others do to the group, and does nothing to it itself. Only an admin decides about
    /// them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// What a newer app says about the chat. It stays there when this one changes something else, and the same goes for
    /// everything in it.
    #[serde(flatten)]
    pub newer: More,
}

/// The features in [`ChatState::needs`] that this version knows the rules of.
const KNOWN_NEEDS: [&str; 0] = [];

/// Some of the people at a home who share more than a chat, see [`hub_protocol::Circle`]. Their hub knows what the group is
/// called and who of that home is in it, because it has to keep everybody else away from their files. The chat follows it.
///
/// It only follows so far, because the hub does not decide who can read messages: whoever is in the group no longer is
/// taken out by the next device that hears of it, but nobody comes in unless somebody in the chat lets them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeGroup {
    pub home: HubKey,
    pub id: Uuid,
    /// When the group last changed before somebody took over what it is called and who is in it.
    pub changed: Timestamp,
    /// People of that home whom somebody in here has let in, but who have no app with keys yet. They come in with the next
    /// change after they do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<Uuid>,
    #[serde(flatten)]
    pub newer: More,
}

/// What stands for a chat wherever it is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Emblem {
    /// The pictures of those who are in it.
    #[default]
    Members,
    Emoji(String),
    Photo(Photo),
}

/// A photo that the hub keeps like the files in messages: sealed with a key that only those in the chat have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Photo {
    /// Another photo has another id.
    pub id: Uuid,
    pub key: Bytes,
    /// Who gave it to the hub. Their devices delete it there when another one takes its place.
    pub from: Address,
    /// What a newer app says about it.
    #[serde(flatten)]
    pub newer: More,
}

/// Somebody wants the AI of a home in the chat. It reads along on the hub of that home, so nobody else decides alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedAi {
    pub home: HubKey,
    /// Who asked first. Anybody can ask for the AI of any home in the chat.
    pub by: Address,
    /// Only its own home knows it, so it is here once somebody of that home has agreed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<Member>,
    /// The homes that have agreed.
    pub agreed: Vec<HubKey>,
    /// What a newer app says about it.
    #[serde(flatten)]
    pub newer: More,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingLink {
    /// The whole link. It has keys in it, which the hub must not see.
    pub link: String,
    /// When it stops working. `None` if that depends on an event in the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// What a newer app says about it.
    #[serde(flatten)]
    pub newer: More,
}

impl MeetingLink {
    pub fn is_over(&self, now: Timestamp) -> bool {
        self.until.is_some_and(|until| until <= now)
    }
}

impl fmt::Debug for MeetingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingLink").field("until", &self.until).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    /// Two people. The AIs of their homes may join them, but nobody else.
    Direct,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub address: Address,
    /// For somebody whose home does not tell us their name.
    pub name: String,
    /// What that home is called.
    #[serde(default)]
    pub home: String,
    pub identity: PublicIdentity,
    /// There are only these. A newer app that needs another one says here which of them comes closest.
    pub role: MemberRole,
    /// What a newer app says about it.
    #[serde(flatten)]
    pub newer: More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    /// May also remove others.
    Admin,
    Member,
    /// The AI of a home. Its home lets it in together with all others in the chat, and everybody can send it away.
    Ai,
}

impl ChatState {
    pub fn member(&self, address: Address) -> Option<&Member> {
        self.members.iter().find(|member| member.address == address)
    }

    pub fn ai_of(&self, home: HubKey) -> Option<&Member> {
        self.members.iter().find(|member| member.role == MemberRole::Ai && member.address.home == home)
    }

    pub fn is_ai(&self, address: Address) -> bool {
        self.member(address).is_some_and(|member| member.role == MemberRole::Ai)
    }

    pub fn asked_for(&self, home: HubKey) -> Option<&AskedAi> {
        self.asked.iter().find(|asked| asked.home == home)
    }

    /// The homes with people in the chat.
    pub fn homes(&self) -> BTreeSet<HubKey> {
        let people = self.members.iter().filter(|member| member.role != MemberRole::Ai);
        people.map(|member| member.address.home).collect()
    }

    pub fn emblem(&self) -> Emblem {
        match &self.photo {
            Some(photo) => Emblem::Photo(photo.clone()),
            None if self.emoji.is_empty() => Emblem::Members,
            None => Emblem::Emoji(self.emoji.clone()),
        }
    }

    pub(crate) fn show(&mut self, emblem: Emblem) {
        (self.emoji, self.photo) = match emblem {
            Emblem::Members => Default::default(),
            Emblem::Emoji(emoji) => (emoji, None),
            Emblem::Photo(photo) => (String::new(), Some(photo)),
        };
    }

    pub fn addresses(&self) -> Vec<Address> {
        self.members.iter().map(|member| member.address).collect()
    }

    /// Asks for the AI of a home, or agrees that it comes in, which is the same. `ai` is needed from its own home.
    pub(crate) fn agree_to_ai(&mut self, home: HubKey, by: Address, ai: Option<Member>) {
        if self.ai_of(home).is_some() || !self.homes().contains(&home) {
            return;
        }
        let place = self.asked.iter().position(|asked| asked.home == home).unwrap_or_else(|| {
            self.asked.push(AskedAi { home, by, ai: None, agreed: Vec::new(), newer: More::new() });
            self.asked.len() - 1
        });
        let asked = &mut self.asked[place];
        asked.ai = ai.filter(|_| by.home == home).or(asked.ai.take());
        if !asked.agreed.contains(&by.home) {
            asked.agreed.push(by.home);
        }
    }

    pub(crate) fn send_ai_away(&mut self, home: HubKey) {
        self.members.retain(|member| member.role != MemberRole::Ai || member.address.home != home);
        self.asked.retain(|asked| asked.home != home);
    }

    /// Lets the AIs in that every home has agreed to. An AI is there for the people of its home, so it goes with the last
    /// of them.
    pub(crate) fn settle(&mut self) {
        let homes = self.homes();
        self.members.retain(|member| member.role != MemberRole::Ai || homes.contains(&member.address.home));
        let is_here = |home, members: &[Member]| {
            members.iter().any(|member| member.role == MemberRole::Ai && member.address.home == home)
        };
        for mut asked in std::mem::take(&mut self.asked) {
            asked.agreed.retain(|home| homes.contains(home));
            if !homes.contains(&asked.home) || is_here(asked.home, &self.members) {
                continue;
            }
            match asked.ai.take_if(|_| homes.iter().all(|home| asked.agreed.contains(home))) {
                Some(ai) => self.members.push(ai),
                None => self.asked.push(asked),
            }
        }
    }

    /// Whether this version knows who may do what in the chat.
    pub fn has_known_rules(&self) -> bool {
        self.needs.iter().all(|name| KNOWN_NEEDS.contains(&name.as_str()))
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("plain data")
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        serde_json::from_slice(bytes).map_err(|_| Error::Forged("a chat that says nothing about itself"))
    }

    /// Who looks after a group when the last admin has gone: whoever has been in it for the longest time. Everybody
    /// comes to the same answer, so nobody can choose themselves.
    pub(crate) fn heir(&self) -> Option<Address> {
        let is_orphan = self.kind == ChatKind::Group && self.members.iter().all(|m| m.role != MemberRole::Admin);
        self.members.iter().find(|member| is_orphan && member.role == MemberRole::Member).map(|member| member.address)
    }

    /// Anybody can work out the id of the chat between two people or of a group. Whoever starts it first says who is in
    /// it, so without this somebody else could have a place in it before the others have written a word.
    pub(crate) fn is_what_its_id_says(&self, chat: Uuid, me: Address, contacts: &[Contact], groups: &[Circle]) -> bool {
        let is_person = |member: &&Member| member.role != MemberRole::Ai;
        let people: Vec<Address> = self.members.iter().filter(is_person).map(|member| member.address).collect();
        match (self.kind, &self.group) {
            (ChatKind::Direct, _) => match people[..] {
                [one, other] => NewChat::id_of_two(one, other) == chat,
                // The other one has left.
                _ => people.len() < 2,
            },
            (ChatKind::Group, Some(group)) => Circle::chat(group.id, group.home) == chat,
            (ChatKind::Group, None) => {
                !contacts.iter().any(|contact| NewChat::id_of_two(me, contact.address) == chat)
                    && !groups.iter().any(|group| Circle::chat(group.id, me.home) == chat)
            }
        }
    }

    /// Whether this member may turn the chat into `next`. Every device decides this for itself, because the hub cannot
    /// and should not. `leaving` are members who said that they want to go.
    ///
    /// Some of it depends on the rules of the chat ([`Self::needs`]). The rest always holds, because it is about who can
    /// read what is said here.
    pub(crate) fn may_become(&self, next: &Self, by: Address, leaving: &[Address]) -> Result<(), Error> {
        let refuse = |why| Err(Error::Forged(why));
        let Some(author) = self.member(by) else { return refuse("a change by someone who is not in the chat") };
        let is_admin = author.role == MemberRole::Admin;
        if self.needs != next.needs && !is_admin {
            return refuse("new rules that only an admin can make");
        }
        let has_known_rules = self.has_known_rules() && next.has_known_rules();
        if author.role == MemberRole::Ai && self != next && has_known_rules {
            return refuse("a change by the AI");
        }
        if self.kind != next.kind {
            return refuse("another kind of chat");
        }
        let group = |state: &Self| state.group.as_ref().map(|group| (group.home, group.id));
        if group(self) != group(next) {
            return refuse("the chat of another group");
        }
        let is_theirs = self.group.as_ref().is_some_and(|group| group.home != author.address.home);
        if is_theirs && (&self.group, &self.title) != (&next.group, &next.title) {
            return refuse("a group that belongs to another home");
        }
        let mut left = self.clone();
        left.members.retain(|member| next.member(member.address).is_some());
        let heir = left.heir();
        for (at, member) in next.members.iter().enumerate() {
            if next.members[..at].iter().any(|other| other.address == member.address) {
                return refuse("someone who is there twice");
            }
            match self.member(member.address) {
                Some(_) if heir == Some(member.address) && member.role == MemberRole::Admin => {}
                Some(before) if before.role != member.role && !is_admin && has_known_rules => {
                    return refuse("a new role that only an admin can give");
                }
                Some(before) if (before.role == MemberRole::Ai) != (member.role == MemberRole::Ai) => {
                    return refuse("an AI that pretends to be a person");
                }
                None if member.role == MemberRole::Admin && !is_admin && has_known_rules => {
                    return refuse("a new admin that only an admin can add");
                }
                None if self.kind == ChatKind::Direct && member.role != MemberRole::Ai => {
                    return refuse("a third person in a chat of two");
                }
                _ => {}
            }
        }
        for ai in next.members.iter().filter(|member| member.role == MemberRole::Ai) {
            let home = ai.address.home;
            if next.ai_of(home).is_some_and(|first| first.address != ai.address) {
                return refuse("a second AI of one home");
            }
            if self.member(ai.address).is_some() {
                continue;
            }
            let asked = self.asked_for(home);
            let is_known = || asked.and_then(|asked| asked.ai.as_ref()).is_some_and(|known| known == ai);
            if author.address.home != home && !is_known() {
                return refuse("an AI that its home did not let in");
            }
            // Whoever comes in together with it, or later, finds it there.
            let has_agreed =
                |home: &HubKey| *home == author.address.home || asked.is_some_and(|asked| asked.agreed.contains(home));
            if !self.homes().intersection(&next.homes()).all(has_agreed) {
                return refuse("an AI that not every home agreed to");
            }
        }
        for asked in &next.asked {
            let before = self.asked_for(asked.home);
            let own = author.address.home;
            let agreed_before = |home: &HubKey| before.is_some_and(|before| before.agreed.contains(home));
            if !asked.agreed.iter().all(|home| *home == own || agreed_before(home)) {
                return refuse("a home that agreed without being asked");
            }
            if asked.home != own && asked.ai != before.and_then(|before| before.ai.clone()) {
                return refuse("an AI that its home did not name");
            }
            let is_ai = |ai: &Member| ai.role == MemberRole::Ai && ai.address.home == asked.home;
            if !asked.ai.as_ref().is_none_or(is_ai) {
                return refuse("somebody else in the place of an AI");
            }
        }
        let gone = self.members.iter().filter(|member| next.member(member.address).is_none());
        for member in gone {
            let may = member.role == MemberRole::Ai
                || leaving.contains(&member.address)
                || (self.kind == ChatKind::Group && (is_admin || !has_known_rules));
            if !may {
                return refuse("someone removed by a member who may not do that");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::Bytes;
    use uuid::Uuid;

    use super::*;

    const OURS: HubKey = HubKey([1; 32]);
    const THEIRS: HubKey = HubKey([2; 32]);
    const OTHERS: HubKey = HubKey([3; 32]);

    fn member(home: HubKey, role: MemberRole) -> Member {
        Member {
            address: Address { home, account: Uuid::new_v4() },
            name: "Someone".into(),
            home: "Home".into(),
            identity: PublicIdentity { signing: Bytes(vec![1]), sealing: Bytes(vec![2]) },
            role,
            newer: More::new(),
        }
    }

    fn group(members: Vec<Member>) -> ChatState {
        let (title, emoji) = Default::default();
        ChatState {
            kind: ChatKind::Group,
            title,
            emoji,
            members,
            photo: None,
            needs: Vec::new(),
            newer: More::new(),
            asked: Vec::new(),
            link: None,
            group: None,
            changed: Timestamp::now(),
        }
    }

    /// What becomes of a chat when somebody asks for an AI or agrees to it.
    fn agrees(before: &ChatState, home: HubKey, by: &Member, ai: Option<&Member>) -> ChatState {
        let mut after = before.clone();
        after.agree_to_ai(home, by.address, ai.cloned());
        after.settle();
        before.may_become(&after, by.address, &[]).unwrap();
        after
    }

    #[test]
    fn an_ai_comes_in_when_every_home_agrees() {
        let [bob, alice] = [OURS, OURS].map(|home| member(home, MemberRole::Member));
        let [kari, eve] = [THEIRS, OTHERS].map(|home| member(home, MemberRole::Member));
        let [our_ai, their_ai] = [OURS, THEIRS].map(|home| member(home, MemberRole::Ai));

        // At home, nobody has to be asked.
        let home = agrees(&group(vec![bob.clone(), alice.clone()]), OURS, &bob, Some(&our_ai));
        assert_eq!(home.ai_of(OURS), Some(&our_ai));

        // Three homes. The one who asks speaks for theirs, and each of the other two has to agree.
        let chat = group(vec![bob.clone(), alice.clone(), kari.clone(), eve.clone()]);
        let asked = agrees(&chat, OURS, &bob, Some(&our_ai));
        assert!(asked.ai_of(OURS).is_none());
        let half = agrees(&asked, OURS, &kari, None);
        assert!(half.ai_of(OURS).is_none());
        let ours = agrees(&half, OURS, &eve, None);
        assert_eq!((ours.ai_of(OURS), ours.asked.len()), (Some(&our_ai), 0));

        // Bob suggests the AI of the others. It cannot come before its own home has agreed.
        let asked = agrees(&agrees(&ours, THEIRS, &bob, None), THEIRS, &eve, None);
        assert!(asked.ai_of(THEIRS).is_none());
        let both = agrees(&asked, THEIRS, &kari, Some(&their_ai));
        assert!(both.ai_of(OURS).is_some() && both.ai_of(THEIRS).is_some());

        // Everybody can send any of them away, and then all of it begins again.
        let mut without = both.clone();
        without.send_ai_away(THEIRS);
        both.may_become(&without, alice.address, &[]).unwrap();
        assert!(without.may_become(&both, kari.address, &[]).is_err());

        // With Kari gone, the only one who stood for her home, its AI goes too.
        let mut left = both.clone();
        left.members.retain(|member| member.address != kari.address);
        left.settle();
        assert!(left.ai_of(THEIRS).is_none() && left.ai_of(OURS).is_some());
        both.may_become(&left, bob.address, &[kari.address]).unwrap();
    }

    #[test]
    fn nobody_takes_a_place_in_a_chat_that_others_have_not_begun() {
        let [bob, alice, eve] = [OURS; 3].map(|home| member(home, MemberRole::Admin));
        let ai = member(OURS, MemberRole::Ai);
        let contacts = [&alice, &eve].map(|who| Contact {
            address: who.address,
            home: "Home".into(),
            person: Some(Uuid::new_v4()),
            name: "Someone".into(),
            identity: None,
        });
        let family = Circle { id: Uuid::new_v4(), ..Circle::of(Vec::new()) };
        let fits = |chat: Uuid, kind: ChatKind, members: &[&Member], of: Option<Uuid>| {
            let of = of.map(|id| HomeGroup {
                home: OURS,
                id,
                changed: Timestamp::UNIX_EPOCH,
                waiting: Vec::new(),
                newer: More::default(),
            });
            let state = ChatState { kind, group: of, ..group(members.iter().copied().cloned().collect()) };
            state.is_what_its_id_says(chat, bob.address, &contacts, std::slice::from_ref(&family))
        };

        let with_alice = NewChat::id_of_two(alice.address, bob.address);
        assert!(fits(with_alice, ChatKind::Direct, &[&bob, &alice], None));
        assert!(fits(with_alice, ChatKind::Direct, &[&bob, &alice, &ai], None));
        assert!(fits(with_alice, ChatKind::Direct, &[&bob], None));
        assert!(!fits(with_alice, ChatKind::Direct, &[&bob, &alice, &eve], None));
        assert!(!fits(with_alice, ChatKind::Direct, &[&bob, &eve], None));
        assert!(!fits(with_alice, ChatKind::Group, &[&bob, &alice, &eve], None));
        assert!(!fits(with_alice, ChatKind::Group, &[&bob, &eve], Some(family.id)));

        let of_the_family = Circle::chat(family.id, OURS);
        assert!(fits(of_the_family, ChatKind::Group, &[&bob, &alice], Some(family.id)));
        assert!(!fits(of_the_family, ChatKind::Group, &[&bob, &alice], Some(Uuid::new_v4())));
        assert!(!fits(of_the_family, ChatKind::Group, &[&bob, &eve], None));
        assert!(fits(Uuid::new_v4(), ChatKind::Group, &[&bob, &eve], None));
    }

    #[test]
    fn nobody_agrees_for_somebody_else() {
        let [bob, kari] = [OURS, THEIRS].map(|home| member(home, MemberRole::Admin));
        let [our_ai, their_ai] = [OURS, THEIRS].map(|home| member(home, MemberRole::Ai));
        let chat = group(vec![bob.clone(), kari.clone()]);
        let refused = |before: &ChatState, after: &ChatState| {
            assert!(matches!(before.may_become(after, bob.address, &[]), Err(Error::Forged(_))));
        };
        let with = |chat: &ChatState, ai: &Member| {
            let mut chat = chat.clone();
            chat.asked.clear();
            chat.members.push(ai.clone());
            chat
        };
        refused(&chat, &with(&chat, &our_ai));
        refused(&chat, &with(&chat, &their_ai));
        let mut both = agrees(&chat, OURS, &bob, Some(&our_ai));
        both.asked[0].agreed.push(THEIRS);
        refused(&chat, &both);

        // Another AI than the one that they agreed to.
        let asked = agrees(&chat, THEIRS, &kari, Some(&their_ai));
        refused(&asked, &with(&asked, &member(THEIRS, MemberRole::Ai)));
        let mut other = asked.clone();
        other.asked[0].ai = Some(member(THEIRS, MemberRole::Ai));
        refused(&asked, &other);
        asked.may_become(&with(&asked, &their_ai), bob.address, &[]).unwrap();

        // Two of one home.
        let ours = agrees(&agrees(&chat, OURS, &bob, Some(&our_ai)), OURS, &kari, None);
        refused(&ours, &with(&ours, &member(OURS, MemberRole::Ai)));
    }

    #[test]
    fn only_those_who_live_there_speak_for_a_group() {
        let [bob, alice] = [OURS, OURS].map(|home| member(home, MemberRole::Admin));
        let eve = member(THEIRS, MemberRole::Admin);
        let chat = ChatState {
            group: Some(HomeGroup {
                home: OURS,
                id: Uuid::nil(),
                changed: Timestamp::UNIX_EPOCH,
                waiting: Vec::new(),
                newer: More::new(),
            }),
            ..group(vec![bob.clone(), alice, eve.clone()])
        };
        let mut newer = chat.clone();
        newer.group.as_mut().unwrap().waiting.push(Uuid::from_u128(1));
        chat.may_become(&newer, bob.address, &[]).unwrap();
        assert!(chat.may_become(&newer, eve.address, &[]).is_err());
        let renamed = ChatState { title: "Football".into(), ..chat.clone() };
        chat.may_become(&renamed, bob.address, &[]).unwrap();
        assert!(chat.may_become(&renamed, eve.address, &[]).is_err());
        let mut other = chat.clone();
        other.group.as_mut().unwrap().id = Uuid::from_u128(2);
        assert!(chat.may_become(&other, bob.address, &[]).is_err());
        assert!(chat.may_become(&ChatState { group: None, ..chat.clone() }, bob.address, &[]).is_err());
    }
}
