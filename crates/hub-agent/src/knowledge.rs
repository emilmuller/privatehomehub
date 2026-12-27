//! Which wikis a piece of work may read and write, and what people said that is worth keeping.
//!
//! The pages themselves, and the rules for them, are in [`hub_wiki`].

use anyhow::Context;
use hub_index::{Audience as Kept, Reader};
use hub_protocol::{
    Audience,
    wiki::{AppliesTo, SaidIn, WikiCard, WikiMemo},
};
use hub_wiki::{Evidence, For, InMind, NewMemo, Origin, Sight, Wiki, says};
use jiff::tz::TimeZone;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    books::{Body, text_of},
    clock,
    context::NONE,
    secrecy::Secrecy,
    tools,
};

/// The list of pages that are only looked up takes at most this many characters.
const LONGEST_LIST: usize = 3000;

/// How many of the last messages somebody may quote from.
const MESSAGES: i64 = 1000;

/// A wiki, and what this work may see and do there.
pub struct Shelf {
    pub wiki: Wiki,
    pub sight: Sight,
    /// What is written here comes from a private conversation, and others must not hear of it through the AI.
    pub is_private: bool,
    /// Who reads it.
    pub audience: Audience,
    /// Whose it is, for the AI.
    whose: String,
}

impl Account {
    /// Whether everybody at home knows what is said here, and nobody else does.
    pub fn is_the_whole_home(&self) -> bool {
        match &self.works_for {
            WorksFor::Person { .. } => false,
            WorksFor::Chat(chat) => chat.is_whole_home() && !chat.has_guests(),
            WorksFor::Home => true,
            WorksFor::Group(_) => false,
        }
    }

    /// The wiki of whoever this is for. That of the family if everybody at home is there.
    pub async fn own_shelf(&self, is_private: bool) -> hub_wiki::Result<Shelf> {
        let wikis = &self.hub.wikis;
        Ok(match &self.works_for {
            _ if self.is_the_whole_home() => home_shelf(wikis.home()),
            WorksFor::Person { user, person } => Shelf {
                wiki: wikis.of(Audience::Private, *user, *person).await?,
                sight: if is_private { Sight::All } else { Sight::Open },
                is_private,
                audience: Audience::Private,
                whose: "only for this person".into(),
            },
            // Everybody in a chat knows all of it.
            WorksFor::Chat(chat) => Shelf {
                wiki: wikis.chat(chat.memory(), !chat.has_guests()).await?,
                sight: Sight::All,
                is_private: false,
                audience: Audience::Private,
                whose: "of this chat".into(),
            },
            WorksFor::Home => home_shelf(wikis.home()),
            // It has no other, so for it, this is not one of several groups.
            WorksFor::Group(group) => Shelf {
                wiki: wikis.circle(group.id()).await?,
                sight: Sight::All,
                is_private: false,
                audience: Audience::Private,
                whose: "of this group".into(),
            },
        })
    }

    /// The one of the family, unless somebody is here who must not see it.
    pub fn shelf_of_the_home(&self) -> Option<Shelf> {
        let may_see = self.chat().is_none_or(|chat| !chat.has_guests());
        may_see.then(|| home_shelf(self.hub.wikis.home()))
    }

    /// The one of those who also share this database. Nothing if somebody is here who must not see it.
    pub async fn shelf_beside(&self, database: Audience) -> anyhow::Result<Option<Shelf>> {
        Ok(match database {
            Audience::Home => self.shelf_of_the_home(),
            Audience::Private => Some(self.own_shelf(true).await?),
            Audience::Circle(group) => Some(self.shelf_of_a_group(group).await?),
        })
    }

    /// The one of a group within reach, see [`Groups`](crate::groups::Groups).
    pub async fn shelf_of_a_group(&self, group: Uuid) -> anyhow::Result<Shelf> {
        let audience = Audience::Circle(group);
        let wiki = match self.works_for {
            WorksFor::Person { user, person } => self.hub.wikis.of(audience, user, person).await?,
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => {
                self.groups.get(group).context("There is no such group here")?;
                self.hub.wikis.circle(group).await?
            }
        };
        Ok(Shelf {
            wiki,
            // All of them know all of it.
            sight: Sight::All,
            is_private: false,
            audience,
            whose: format!("in {}", self.groups.names().await?.of(audience)),
        })
    }

    /// All that somebody may look at who may know this: the own one first, then that of the family, then those of groups.
    pub async fn shelves(&self, secrecy: &Secrecy) -> anyhow::Result<Vec<Shelf>> {
        let own = self.own_shelf(*secrecy == Secrecy::Own).await?;
        let home = self.shelf_of_the_home().filter(|_| own.audience != Audience::Home);
        let mut shelves: Vec<Shelf> = [Some(own), home].into_iter().flatten().collect();
        for group in self.groups.all() {
            if secrecy.clone().and(Audience::Circle(group.id).into()) == *secrecy {
                shelves.push(self.shelf_of_a_group(group.id).await?);
            }
        }
        Ok(shelves)
    }

    /// Something that was kept from a talk, in one of them, and who may know it.
    pub async fn memo(&self, id: Uuid) -> anyhow::Result<Option<(WikiMemo, Secrecy)>> {
        for shelf in self.shelves(&Secrecy::Own).await? {
            if let Some(memo) = shelf.wiki.memo(id).await? {
                let secrecy = match shelf.audience {
                    Audience::Private => memo.private.into(),
                    audience => audience.into(),
                };
                return Ok(Some((memo, secrecy)));
            }
        }
        Ok(None)
    }

    /// Everything within reach of this account.
    pub fn reader(&self) -> Reader {
        match &self.works_for {
            WorksFor::Person { user, person } => Reader::who_lives_here(*user, *person),
            WorksFor::Chat(chat) => match self.groups.all().first() {
                Some(group) => Reader::chat_of_a_circle(chat.memory(), group.id),
                None => Reader::chat(chat.memory(), !chat.has_guests()),
            },
            WorksFor::Home => Reader::home(),
            WorksFor::Group(group) => Reader::circle(group.id()),
        }
    }

    /// The wikis that keep what is said here: that of the family if everybody at home is there, and otherwise those of
    /// everybody who is.
    pub fn who_keeps_it(&self, is_private: bool) -> Vec<For> {
        match &self.works_for {
            _ if self.is_the_whole_home() => vec![FOR_THE_HOME],
            WorksFor::Person { user, .. } => vec![For { whose: Kept::Own(*user), private: is_private }],
            WorksFor::Chat(chat) => {
                let room = chat.room();
                let people = room.people.iter().filter_map(|member| member.account);
                // Not everybody at home was there, so their AI keeps it to itself.
                let people = people.map(|user| For { whose: Kept::Own(user), private: true });
                std::iter::once(For { whose: Kept::Own(room.memory), private: false }).chain(people).collect()
            }
            WorksFor::Home => vec![FOR_THE_HOME],
            WorksFor::Group(group) => vec![For { whose: Kept::Own(group.id()), private: false }],
        }
    }

    pub async fn zone(&self) -> sqlx::Result<TimeZone> {
        Ok(clock::zone(&self.time_zone().await?))
    }
}

pub const FOR_THE_HOME: For = For { whose: Kept::Home, private: false };

fn home_shelf(wiki: Wiki) -> Shelf {
    let whose = "for everyone at home".into();
    Shelf { wiki, sight: Sight::All, is_private: false, audience: Audience::Home, whose }
}

impl Shelf {
    pub fn whose(&self) -> &str {
        &self.whose
    }

    /// Who may know what is on it.
    pub fn secrecy(&self) -> Secrecy {
        match self.audience {
            // Of the person's own, there is what everyone may hear of.
            Audience::Private => (self.sight == Sight::All).into(),
            audience => audience.into(),
        }
    }
}

/// Where the AI finds something that a line rests on, by the id that the search or a page shows.
pub async fn evidence(account: &Account, shelf: &Shelf, id: Uuid) -> hub_wiki::Result<Option<Evidence>> {
    if shelf.wiki.has_source(id).await? {
        return Ok(Some(Evidence::Source(id)));
    }
    Ok(account.hub.index.named(&account.reader(), id).await.map(Evidence::Thing))
}

/// Finds who said these words here, and when. Only what a person said counts, and never the AI itself.
pub async fn who_said(account: &Account, talk: Uuid, is_private: bool, quote: &str) -> anyhow::Result<Option<NewMemo>> {
    match &account.works_for {
        WorksFor::Person { user, person } => {
            // The answer to a question of the AI is something that they said, too.
            let rows: Vec<(Uuid, Uuid, SqlTimestamp, Json<Body>)> = sqlx::query_as(
                "select e.id, e.conversation_id, e.created_at, e.body
                 from entries e join conversations c on c.id = e.conversation_id
                 where (e.kind = 'person' or e.kind = 'result' and e.body->>'name' = any($1))
                     and ($2 or c.id = $3 or not c.private) and not e.replaced
                 order by e.conversation_id = $3 desc, e.id desc limit $4",
            )
            .bind([tools::ASK_PERSON, tools::ASK_WHO_SEES].as_slice())
            .bind(is_private)
            .bind(talk)
            .bind(MESSAGES)
            .fetch_all(&account.books.pool)
            .await?;
            let said = rows.into_iter().find(|(.., body)| match &body.0 {
                Body::Person { content, pressed: None, .. } => says(&text_of(content), quote),
                Body::Result { output, failed, .. } => !failed && says(output, quote),
                _ => false,
            });
            let Some((message, talk, at, _)) = said else { return Ok(None) };
            Ok(Some(NewMemo {
                text: String::new(),
                quote: quote.trim().to_owned(),
                by: Some(*user),
                by_name: name_of(account, *person).await?,
                at: at.to_jiff(),
                origin: Some(Origin { talk, message, said_in: SaidIn::Assistant }),
                also_from: Vec::new(),
                outside: false,
            }))
        }
        WorksFor::Chat(chat) => {
            type Heard = (String, String, SqlTimestamp, Option<Uuid>, Option<Uuid>);
            let heard: Vec<Heard> = sqlx::query_as(
                "select who, text, said_at, message, account from heard
                 where who is not null and not by_ai order by id desc",
            )
            .fetch_all(&account.books.pool)
            .await?;
            let said = heard.into_iter().find(|(_, text, ..)| says(text, quote));
            Ok(said.map(|(who, _, at, message, by)| NewMemo {
                text: String::new(),
                quote: quote.trim().to_owned(),
                outside: by.is_none(),
                by,
                by_name: who,
                at: at.to_jiff(),
                origin: message.map(|message| Origin { talk: chat.room().chat, message, said_in: SaidIn::Chat }),
                also_from: Vec::new(),
            }))
        }
        WorksFor::Home | WorksFor::Group(_) => Ok(None),
    }
}

/// The name of this person, or nothing.
pub async fn name_of(account: &Account, person: Uuid) -> anyhow::Result<String> {
    Ok(account.home.home.person(person).await?.map(|person| person.name).unwrap_or_default())
}

/// What the AI has in mind about the family and whoever it works for, by topic, so that only what has changed is told
/// again. Whoever works on files on somebody's computer only needs what is `only_own`, and all skills. The rest is there when
/// they look.
pub async fn topics(account: &Account, secrecy: &Secrecy, only_own: bool) -> anyhow::Result<Vec<(String, String)>> {
    let zone = account.zone().await?;
    let mut topics = Vec::new();
    for (n, shelf) in account.shelves(secrecy).await?.into_iter().enumerate() {
        let InMind { always, memos, others, instructions, off, hidden } = shelf.wiki.in_mind(shelf.sight).await?;
        let whose = shelf.whose();
        topics.push((format!("{SKILLS}{whose})"), list(&instructions)));
        if !off.is_empty() {
            let names = off.iter().map(|card| format!("- {}", card.name)).collect();
            topics.push((format!("{OFF}{whose})"), short(names)));
        }
        if only_own && n > 0 {
            continue;
        }
        for page in always {
            topics.push((format!("{PAGE}{}” ({whose})", page.card.name), page.text));
        }
        topics.push((format!("Other pages of the wiki ({whose})"), list(&others)));
        let memos: Vec<String> = memos.iter().map(|memo| format!("- {}", in_words(memo, &zone))).collect();
        topics.push((format!("Kept lately and not on a page yet ({whose})"), short(memos)));
        if !only_own {
            let questions = shelf.wiki.questions(shelf.sight).await?;
            let questions = questions.iter().map(|open| format!("- {} (id {})", open.question, open.id)).collect();
            topics.push((format!("What the wiki does not know yet ({whose})"), short(questions)));
        }
        if hidden > 0 {
            let text = format!(
                "There are {hidden} pages and memos from private conversations that are not shown here. search finds them \
                 when you need them. That makes this conversation private."
            );
            topics.push(("Not shown".into(), text));
        }
    }
    Ok(topics)
}

/// The same for a single question about somebody: the pages that are always in mind, and what was kept lately.
pub async fn always_known(account: &Account) -> anyhow::Result<Vec<String>> {
    let mut known = Vec::new();
    for shelf in account.shelves(&Secrecy::Own).await? {
        let InMind { always, memos, .. } = shelf.wiki.in_mind(shelf.sight).await?;
        known.extend(always.into_iter().map(|page| page.text));
        known.extend(memos.iter().map(|memo| format!("- {}", memo.text)));
    }
    Ok(known)
}

/// Skills, and what people want for something such as their mail. Both are read when it comes to that.
const SKILLS: &str = "Skills and instructions to read before you do something like that (";

/// Without them, it would write the same again under another name.
const OFF: &str = "Skills that people turned off, so don't use them or write another one for the same (";

/// What the topic of a page that is always in mind begins with.
pub const PAGE: &str = "Page “";

/// A memo with who said it.
pub fn in_words(memo: &WikiMemo, zone: &TimeZone) -> String {
    let day = zone.to_datetime(memo.at).strftime("%-d %B %Y");
    match &memo.by {
        Some(by) => format!("{} ({by}, {day})", memo.text),
        None => format!("{} ({day})", memo.text),
    }
}

/// One line for each page.
pub fn list(cards: &[WikiCard]) -> String {
    let line = |card: &WikiCard| match card.applies_to {
        Some(AppliesTo::WhenItFits) => format!("- {}: {}", card.name, card.about),
        Some(AppliesTo::WhenAsked) => {
            format!("- {}: {}. {ONLY_WHEN_ASKED}", card.name, card.about.trim_end_matches('.'))
        }
        _ => format!("- {}: {}", path(card), card.about),
    };
    short(cards.iter().map(line).collect())
}

/// What it hears about a skill that it doesn't use on its own.
pub const ONLY_WHEN_ASKED: &str = "Only when the person asks for it by name";

/// Such as `House/Kitchen`.
pub fn path(card: &WikiCard) -> String {
    if card.folder.is_empty() { card.name.clone() } else { format!("{}/{}", card.folder, card.name) }
}

fn short(lines: Vec<String>) -> String {
    if lines.is_empty() {
        return NONE.into();
    }
    let mut text = String::new();
    for (shown, line) in lines.iter().enumerate() {
        if text.len() + line.len() > LONGEST_LIST {
            text += &format!("[{} more. search finds them.]", lines.len() - shown);
            break;
        }
        text += line;
        text.push('\n');
    }
    text.trim_end().into()
}
