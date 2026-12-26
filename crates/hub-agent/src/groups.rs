//! Groups at home, as far as whoever the AI works for is in them.
//!
//! A group is a [`Circle`]: some of the people at home, who share things that the others do not know of. The AI of a
//! person gets to what is in theirs and hears of no other. In the chat of a group it gets to what that group has, for as
//! long as nobody is there who is not in the group. Other chats have none, because anyone may come into them, and neither
//! has the household, because everyone sees what the AI does for it.
//!
//! The wiki of a [`Group`] has a keeper of its own, for whom there is nothing but this group and the home.

use std::sync::Arc;

use hub_home::{Circles, Home, HomeError, PrivateHomes};
use hub_protocol::{Audience, Circle, Person};
use uuid::Uuid;

use crate::{
    account::{Space, WorksFor},
    chat::Chat,
};

/// The only way of the harness to what belongs to a group.
pub struct Groups {
    whose: Whose,
    home: Home,
    private_homes: PrivateHomes,
}

/// Whose groups are within reach.
enum Whose {
    Person(Uuid),
    /// At most the one that the chat belongs to.
    Chat(Arc<Chat>),
    Nobody,
}

impl Groups {
    pub fn new(works_for: &WorksFor, home: Home, private_homes: PrivateHomes) -> Self {
        let whose = match works_for {
            WorksFor::Person { person, .. } => Whose::Person(*person),
            WorksFor::Chat(chat) => Whose::Chat(chat.clone()),
            WorksFor::Home | WorksFor::Group(_) => Whose::Nobody,
        };
        Self { whose, home, private_homes }
    }

    /// Those that they are in at this moment.
    pub fn all(&self) -> Vec<Circle> {
        match &self.whose {
            Whose::Person(person) => self.private_homes.circles().of(*person),
            Whose::Chat(chat) => self.of_chat(chat).into_iter().collect(),
            Whose::Nobody => Vec::new(),
        }
    }

    /// `None` as well if they are not in it, or not any more.
    pub fn get(&self, id: Uuid) -> Option<Circle> {
        match &self.whose {
            Whose::Person(person) => self.private_homes.circles().for_person(id, *person),
            Whose::Chat(_) | Whose::Nobody => self.all().into_iter().find(|group| group.id == id),
        }
    }

    /// The group whose chat it is. Somebody can be in the chat a little longer than in the group, and until they are gone
    /// from both, the AI must not tell anything there that only the group knows.
    fn of_chat(&self, chat: &Chat) -> Option<Circle> {
        let group = self.private_homes.circles().get(chat.group()?)?;
        let is_in = |person: Option<Uuid>| person.is_some_and(|person| group.people.contains(&person));
        chat.people().into_iter().all(is_in).then_some(group)
    }

    /// The group without a name that has exactly these people and the person in it.
    pub fn of_exactly(&self, others: &[Uuid]) -> Option<Circle> {
        let Whose::Person(me) = self.whose else { return None };
        let is_it = |circle: &Circle| {
            let is_in = |id: &Uuid| others.contains(id) || *id == me;
            circle.name.is_none()
                && circle.people.iter().all(is_in)
                && others.iter().all(|id| circle.people.contains(id))
        };
        self.all().into_iter().find(is_it)
    }

    /// The same, and makes it if it is not there yet.
    pub async fn with(&self, others: &[Uuid]) -> Result<Circle, HomeError> {
        let Whose::Person(person) = self.whose else { return Err(HomeError::NoSuchCircle) };
        self.private_homes.circles().with(person, others.iter().copied()).await
    }

    pub async fn open(&self, id: Uuid) -> Result<Space, HomeError> {
        self.get(id).ok_or(HomeError::NoSuchCircle)?;
        Ok(self.private_homes.open(id).await?.into())
    }

    /// The database of someone in a chat, by their account, to write down what they said themselves. Nothing that is in
    /// there may ever get into the chat.
    pub async fn of_member(&self, account: Uuid) -> Result<Home, HomeError> {
        Ok(self.private_homes.open(account).await?.home)
    }

    /// What each of them is called.
    pub async fn names(&self) -> Result<Names, HomeError> {
        let groups = self.all();
        let home = if groups.is_empty() { Vec::new() } else { self.home.people().await? };
        let me = match self.whose {
            Whose::Person(person) => Some(person),
            Whose::Chat(_) | Whose::Nobody => None,
        };
        Ok(Names(groups.into_iter().map(|circle| Named::new(circle, &home, me)).collect()))
    }
}

/// The one group that the AI works for while it keeps its wiki.
pub struct Group {
    id: Uuid,
    circles: Circles,
}

impl Group {
    pub fn new(id: Uuid, circles: Circles) -> Self {
        Self { id, circles }
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    /// Who is in it at this moment. Nobody if it is gone.
    pub fn people(&self) -> Vec<Uuid> {
        self.circles.get(self.id).map(|circle| circle.people).unwrap_or_default()
    }

    /// Such as "Anna and Emil" or "Parents (Anna and Emil)".
    pub async fn who(&self, home: &Home) -> Result<String, HomeError> {
        let circle = self.circles.get(self.id).ok_or(HomeError::NoSuchCircle)?;
        Ok(Named::new(circle, &home.people().await?, None).for_people())
    }
}

/// Groups by name, for the AI and for people.
pub struct Names(Vec<Named>);

pub struct Named {
    pub id: Uuid,
    name: Option<String>,
    /// Everyone in it besides the person whom the AI works for.
    others: Vec<String>,
}

impl Names {
    pub fn all(&self) -> &[Named] {
        &self.0
    }

    /// Where something is, for the AI. It says the same when it wants to put something there.
    pub fn of(&self, audience: Audience) -> String {
        match audience {
            Audience::Home => "home".into(),
            Audience::Private => "private".into(),
            // They can have left it just now.
            Audience::Circle(id) => self.get(id).map_or_else(|| "a group".into(), Named::for_the_ai),
        }
    }

    /// Who sees something, for people: "everyone at home", "Alice and Emma" or "Parents (Alice)".
    pub fn who(&self, audience: Audience) -> String {
        match audience {
            Audience::Home => EVERYONE.into(),
            Audience::Private => "only you".into(),
            Audience::Circle(id) => self.get(id).map_or_else(|| "a group".into(), Named::for_people),
        }
    }

    fn get(&self, id: Uuid) -> Option<&Named> {
        self.0.iter().find(|named| named.id == id)
    }
}

/// For people.
pub const EVERYONE: &str = "everyone at home";

impl Named {
    /// As `me` calls it, who is left out.
    fn new(circle: Circle, home: &[Person], me: Option<Uuid>) -> Self {
        let others = circle.people.iter().filter(|id| Some(**id) != me);
        let others = others.filter_map(|id| home.iter().find(|person| person.id == *id));
        let mut others: Vec<String> = others.map(|person| person.name.clone()).collect();
        others.sort_by_key(|name| name.to_lowercase());
        Self { id: circle.id, name: circle.name, others }
    }

    fn for_the_ai(&self) -> String {
        let others = self.others.join(", ");
        match &self.name {
            Some(name) => format!("“{name}” ({others})"),
            None => format!("“{others}”"),
        }
    }

    fn for_people(&self) -> String {
        let others = listed(&self.others);
        match &self.name {
            Some(name) if others.is_empty() => name.clone(),
            Some(name) => format!("{name} ({others})"),
            None => others,
        }
    }
}

/// Such as "Alice, Emma and Rose".
pub fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}
