use hub_search::Key;
use hub_web::SignedIn;
use uuid::Uuid;

use crate::Audience;

/// Somebody who looks for something, as the shelves they can open.
///
/// Only make one from somebody whom the hub has let in, or from the account that the AI works for. There is no way to add
/// a shelf to it later.
///
/// Everybody leaves out what is hidden from the AI, see [`Source::hidden`](crate::Source::hidden). Only somebody who asks in
/// person finds that as well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    audiences: Vec<Audience>,
    /// Also opens the shelves of the circles that this person is in at that moment.
    pub(crate) person: Option<Uuid>,
    /// Also opens the shelf of this circle, for as long as it is there.
    pub(crate) circle: Option<Uuid>,
    pub(crate) only_open: bool,
    pub(crate) except: Vec<Key>,
    pub(crate) with_hidden: bool,
}

impl Reader {
    /// Somebody who lives here: what everybody may see, what is theirs, and what is in their circles.
    pub fn who_lives_here(user: Uuid, person: Uuid) -> Self {
        Self { person: Some(person), ..Self::of(vec![Audience::Home, Audience::Own(user)]) }
    }

    /// Nobody in particular, for work that everybody can see.
    pub fn home() -> Self {
        Self::of(vec![Audience::Home])
    }

    /// Those who are in a chat with the AI. If somebody else is there too, such as a guest from another home, they must not
    /// find what belongs to the family.
    pub fn chat(memory: Uuid, sees_the_home: bool) -> Self {
        let own = Audience::Own(memory);
        Self::of(if sees_the_home { vec![Audience::Home, own] } else { vec![own] })
    }

    /// Those who are in the chat of a circle with the AI, and all of them are in the circle.
    pub fn chat_of_a_circle(memory: Uuid, circle: Uuid) -> Self {
        Self { circle: Some(circle), ..Self::chat(memory, true) }
    }

    /// Nobody in particular, for work that everybody in this circle can see.
    pub fn circle(id: Uuid) -> Self {
        Self::of(vec![Audience::Home, Audience::Own(id)])
    }

    fn of(audiences: Vec<Audience>) -> Self {
        Self { audiences, person: None, circle: None, only_open: false, except: Vec::new(), with_hidden: false }
    }

    /// For work that others will see: leaves out what is private to this person.
    pub fn only_open(self) -> Self {
        Self { only_open: true, ..self }
    }

    /// Leaves out what is hidden from the assistant, also for somebody who asks in person.
    pub(crate) fn without_hidden(self) -> Self {
        Self { with_hidden: false, ..self }
    }

    /// Leaves these out as well, because they are in front of whoever asks.
    pub fn except(mut self, keys: impl IntoIterator<Item = Key>) -> Self {
        self.except.extend(keys);
        self
    }

    /// Without those of their circles, see [`Index::audiences`](crate::Index).
    pub fn audiences(&self) -> &[Audience] {
        &self.audiences
    }
}

impl From<&SignedIn> for Reader {
    /// Being the owner of the hub opens nothing more.
    fn from(who: &SignedIn) -> Self {
        Self { with_hidden: !who.is_assistant, ..Self::who_lives_here(who.user_id, who.person_id) }
    }
}
