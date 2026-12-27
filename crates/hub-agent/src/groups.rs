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
use hub_protocol::{Audience, Chosen, Circle, Person};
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

    /// What exactly these groups and people share with the person. `None` if that is nothing yet.
    pub fn of_exactly(&self, chosen: &Chosen) -> Result<Option<Circle>, HomeError> {
        let Whose::Person(person) = self.whose else { return Err(HomeError::NoSuchCircle) };
        self.private_homes.circles().find(person, chosen)
    }

    /// The same, and makes it if it is not there yet.
    pub async fn with(&self, chosen: &Chosen) -> Result<Circle, HomeError> {
        let Whose::Person(person) = self.whose else { return Err(HomeError::NoSuchCircle) };
        self.private_homes.circles().with(person, chosen).await
    }

    /// Everyone who would see it besides the person.
    pub fn people(&self, chosen: &Chosen) -> Vec<Uuid> {
        let me = self.me();
        self.circle(chosen).people.into_iter().filter(|person| *person != me).collect()
    }

    /// The circle that would be made for these.
    pub fn circle(&self, chosen: &Chosen) -> Circle {
        chosen.circle(self.me(), &self.all())
    }

    /// Who these would be, for people.
    pub async fn who(&self, chosen: &Chosen) -> Result<String, HomeError> {
        let (me, groups) = (self.me(), self.all());
        let circle = chosen.circle(me, &groups);
        Ok(Named::new(&circle, &groups, &self.home.people().await?, Some(me)).for_people())
    }

    /// The nil id where the AI works for several.
    fn me(&self) -> Uuid {
        match self.whose {
            Whose::Person(person) => person,
            Whose::Chat(_) | Whose::Nobody => Uuid::nil(),
        }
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
        Ok(Names(groups.iter().map(|circle| Named::new(circle, &groups, &home, me)).collect()))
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
        Ok(Named::new(&circle, &[], &home.people().await?, None).for_people())
    }
}

/// Groups by name, for the AI and for people.
pub struct Names(Vec<Named>);

pub struct Named {
    pub id: Uuid,
    /// What it is called: the name of a group, or of several groups and of the people besides. Nothing if it is only for
    /// people.
    names: Vec<String>,
    /// Everyone in it besides the person whom the AI works for.
    others: Vec<String>,
    /// More people can come in without them, see [`Circle::can_grow`].
    can_grow: bool,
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
    /// As `me` calls it, who is left out. `circles` are those that they are in.
    fn new(circle: &Circle, circles: &[Circle], home: &[Person], me: Option<Uuid>) -> Self {
        let in_order = |mut names: Vec<String>| {
            names.sort_by_key(|name| name.to_lowercase());
            names
        };
        let people = |ids: &[Uuid]| {
            let others = ids.iter().filter(|id| Some(**id) != me);
            let others = others.filter_map(|id| home.iter().find(|person| person.id == *id));
            in_order(others.map(|person| person.name.clone()).collect())
        };
        let of_groups = circles.iter().filter(|group| circle.groups.contains(&group.id));
        let of_groups = of_groups.chain([circle]).filter_map(|group| group.name.clone());
        let mut names = in_order(of_groups.collect());
        names.extend(people(&circle.besides));
        Self { id: circle.id, names, others: people(&circle.people), can_grow: circle.can_grow }
    }

    fn for_the_ai(&self) -> String {
        let others = self.others.join(", ");
        let words = match self.names.is_empty() {
            true => format!("“{others}”"),
            false => format!("“{}” ({others})", self.names.join(", ")),
        };
        if self.can_grow { format!("{words}, to which someone else can add more people") } else { words }
    }

    fn for_people(&self) -> String {
        let others = hub_words::listed(&self.others);
        let words = match self.names.is_empty() {
            true => others,
            false if others.is_empty() => hub_words::listed(&self.names),
            false => format!("{} ({others})", hub_words::listed(&self.names)),
        };
        if self.can_grow { format!("{words}, and people who are added later") } else { words }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_groups_and_people_have_one_name() {
        let id = Uuid::from_u128;
        let home = ["Emil Berg", "Anna Berg", "Leo", "Ida"].map(String::from);
        let home: Vec<Person> = (1..).map(id).zip(home).map(|(id, name)| Person { id, name }).collect();
        let circle =
            |number, people: &[u128]| Circle { id: id(number), ..Circle::of(people.iter().copied().map(id).collect()) };
        let football = Circle { name: Some("Football".into()), ..circle(11, &[1, 3]) };
        let both = Circle { groups: vec![id(11)], besides: vec![id(2)], ..circle(12, &[1, 2, 3]) };
        let circles = [football, both];
        let named = |circle: &Circle, me| Named::new(circle, &circles, &home, Some(id(me)));
        let both = named(&circles[1], 1);
        assert_eq!(both.for_the_ai(), "“Football, Anna Berg” (Anna Berg, Leo)");
        assert_eq!(both.for_people(), "Football and Anna Berg (Anna Berg and Leo)");
        let as_anna = named(&Circle { can_grow: true, ..circle(12, &[1, 2, 3]) }, 2);
        assert_eq!(as_anna.for_people(), "Emil Berg and Leo, and people who are added later");
    }
}
