//! What people read about other homes on the page Activity, see [`hub_home::activity`]: who shares what with them, and
//! what left this home for another one.
//!
//! Everything about it is said here, in the same words for all parts of the hub. A part that gives something to another
//! home calls [`Homes::gave`], and one that sends something calls [`Homes::sent`]. What homes ask of each other all the
//! time is one line a day for each home, with everything that went there. Whoever cannot see a thing does not read about
//! it here either: a line is written where the thing itself is.

use std::{collections::HashMap, sync::PoisonError};

use hub_home::{Doer, Entry};
use hub_protocol::{
    Audience, POSTS,
    homes::{ALBUMS, Access, CALENDARS, FILES, PEOPLE, SCREENS},
};
use hub_words::capital;
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{FromHome, Homes, Share, store::ShareRow};

/// Something that another home got because it is shared with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gave {
    /// What it is right now, or a list of what is in it. Their hub asks whenever something changes.
    ItsState,
    /// One of the files in it. Their hub only asks once somebody there looks at it.
    File(Uuid, Content),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Photo,
    Video,
    Other,
}

impl Content {
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Photo => ("photo", "photos"),
            Self::Video => ("video", "videos"),
            Self::Other => ("file", "files"),
        }
    }

    /// `hub-files` takes it out before any of them leaves the home.
    fn without(self) -> &'static str {
        match self {
            Self::Photo | Self::Video => ", without the location",
            Self::Other => "",
        }
    }
}

/// Something that somebody at home sends to another one. Only whoever it is about hears of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parcel {
    Message,
    /// A photo or another file in a chat.
    Attachment,
    /// Where somebody is, for as long as they share it in a chat.
    Location,
    Call,
    /// A comment, a heart, or taking one back.
    Comment,
    /// Somebody looks at a page of another home, or does something there.
    Visit {
        page: String,
    },
    /// A copy of a page, with nothing that was saved on it.
    AddOn {
        page: String,
    },
    /// Something that somebody here would like to have.
    FeatureRequest {
        title: String,
    },
}

/// What was said already, so that a busy day is not looked up again and again.
#[derive(Default)]
pub(crate) struct Today {
    day: Date,
    /// By home, file and thing: in which hour.
    given: HashMap<(Uuid, Uuid, String), i8>,
}

/// A thing with its kind, for the middle of a sentence.
fn thing(area: &str, label: &str) -> String {
    match area {
        CALENDARS => format!("the calendar {label}"),
        ALBUMS => format!("the album {label}"),
        SCREENS => format!("the page {label}"),
        POSTS => format!("the post “{label}”"),
        _ => label.to_owned(),
    }
}

/// What a home gets of something all the time.
fn state_of(area: &str, label: &str, access: Access) -> String {
    match area {
        _ if access == Access::Busy => allowed(area, label, access),
        ALBUMS => format!("The list of photos in the album {label}"),
        FILES => format!("Names, sizes and dates: {label}"),
        PEOPLE => format!("The name and picture of {label}"),
        _ => capital(&thing(area, label)),
    }
}

/// What a home can have from now on.
fn allowed(area: &str, label: &str, access: Access) -> String {
    match access {
        _ if area == PEOPLE => state_of(area, label, access),
        Access::Busy => format!("Only the times in {}", thing(area, label)),
        Access::Read => format!("{}, to view", capital(&thing(area, label))),
        Access::Edit => format!("{}, to view and edit", capital(&thing(area, label))),
    }
}

/// Whose database the line belongs in, for something that these people can see.
fn owner(audience: Audience, by: Uuid) -> Option<Uuid> {
    match audience {
        Audience::Home => None,
        Audience::Private => Some(by),
        Audience::Circle(circle) => Some(circle),
    }
}

impl Homes {
    /// A home got something that is shared with it. Costs next to nothing, however often it is said.
    pub fn gave(&self, home: Uuid, area: &str, item: &str, what: Gave) {
        if !self.is_news(home, item, what) {
            return;
        }
        let (homes, area, item) = (self.clone(), area.to_owned(), item.to_owned());
        tokio::spawn(async move {
            let Some(home) = homes.connected_among([home]).pop() else { return };
            match homes.0.store.given(home.id, &area, &item).await {
                Ok(Some(share)) => homes.0.journal.add(owner(share.audience, share.by), given(&home, &share, what)),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "it could not be noted what another home got"),
            }
        });
    }

    /// Each file counts once a day. The journal itself knows what else it has heard today, so it is enough not to ask it
    /// all the time.
    fn is_news(&self, home: Uuid, item: &str, what: Gave) -> bool {
        let now = ZonedDateTime::now();
        let (file, hour) = match what {
            Gave::ItsState => (Uuid::nil(), now.hour()),
            Gave::File(file, _) => (file, 0),
        };
        let mut today = self.0.today.lock().unwrap_or_else(PoisonError::into_inner);
        if today.day != now.date() {
            *today = Today { day: now.date(), ..Today::default() };
        }
        today.given.insert((home, file, item.to_owned()), hour) != Some(hour)
    }

    /// Whoever is behind what runs right now sends something to other homes. `owner` is the account that hears of it.
    pub fn sent(&self, owner: Uuid, to: impl IntoIterator<Item = Uuid>, parcel: &Parcel) {
        let doer = Doer::now();
        for home in self.connected_among(to) {
            self.0.journal.add(Some(owner), parcel_to(&home, parcel).by(doer.as_ref()));
        }
    }

    /// Something that another home shares was changed from here. `added` is the file that was put into it, if it was one.
    pub fn changed_theirs(&self, home: Uuid, area: &str, item: &str, added: Option<Content>) {
        let doer = Doer::now();
        let (homes, area, item) = (self.clone(), area.to_owned(), item.to_owned());
        tokio::spawn(async move {
            let Some(home) = homes.connected_among([home]).pop() else { return };
            match homes.0.store.received().await {
                Ok(received) => {
                    let of =
                        received.into_iter().find(|got| (got.home, &got.area, &got.item) == (home.id, &area, &item));
                    if let Some(of) = of {
                        homes.0.journal.add(None, changed(&home, &area, &of.name, added, doer.as_ref()));
                    }
                }
                Err(error) => tracing::warn!(%error, "it could not be noted what went to another home"),
            }
        });
    }

    fn connected_among(&self, homes: impl IntoIterator<Item = Uuid>) -> Vec<FromHome> {
        let connected = self.connected();
        homes.into_iter().filter_map(|id| connected.iter().find(|home| home.id == id).cloned()).collect()
    }

    // What people do

    pub(crate) async fn note_shared(&self, home: Uuid, share: &Share<'_>, earlier: Option<ShareRow>) {
        let Some(home) = self.connected_among([home]).pop() else { return };
        let Share { area, item, label, by, audience, access, .. } = *share;
        let (key, title) = match earlier {
            Some(earlier) if earlier.access.0 == access => return,
            Some(_) => ("access", format!("Changed what {} can do with {}", home.name, thing(area, label))),
            None if area == PEOPLE && is_doer(item) => ("share", format!("Became visible to {}", home.name)),
            None if area == PEOPLE => ("share", format!("Made {label} visible to {}", home.name)),
            None => ("share", format!("Shared {} with {}", thing(area, label), home.name)),
        };
        let said = Entry::hub(format!("{key}:{}:{area}:{item}", home.id), title).by(Doer::now().as_ref());
        self.0.journal.write(owner(audience, by), said.sent(&home.name, allowed(area, label, access))).await;
    }

    /// `is_gone` if there is nothing left that could be shared.
    pub(crate) async fn note_stopped(&self, share: ShareRow, is_gone: bool) {
        let Some(home) = self.connected_among([share.home]).pop() else { return };
        let ShareRow { area, item, label, by, audience, .. } = share;
        let title = match area.as_str() {
            PEOPLE if is_doer(&item) => format!("Stopped being visible to {}", home.name),
            PEOPLE => format!("Hid {label} from {}", home.name),
            _ => format!("Stopped sharing {} with {}", thing(&area, &label), home.name),
        };
        let doer = Doer::now();
        let said = Entry::hub(format!("unshare:{}:{area}:{item}", home.id), title).by(doer.as_ref());
        let said = match (is_gone, doer) {
            (true, _) => said.because("It was deleted"),
            (false, Some(_)) => said,
            (false, None) => said.because("It was deleted, or the person who shared it can't see it anymore"),
        };
        self.0.journal.write(owner(audience, by), said).await;
    }

    pub(crate) fn note_introduced(&self, home: &FromHome) {
        self.0.journal.add(None, updates(home).sent(&home.name, ADDRESS));
    }

    /// `invited` is whoever here made the invitation that the other home has accepted, and `find` the names of those
    /// who can be found there from now on.
    pub(crate) async fn note_connected(&self, home: Uuid, invited: Option<&str>, find: &[String]) {
        let Some(home) = self.connected_among([home]).pop() else { return };
        let said = Entry::hub(format!("connect:{}", home.id), format!("Connected with {}", home.name));
        let said = match invited {
            None => said.by(Doer::now().as_ref()),
            Some(whose) => said.because(format!("Someone there accepted an invitation from {whose}")),
        };
        let said = said.sent(&home.name, ADDRESS);
        let said = find.iter().fold(said, |said, name| said.sent(&home.name, state_of(PEOPLE, name, Access::Read)));
        self.0.journal.write(None, said).await;
    }

    pub(crate) async fn note_ended(&self, home: &FromHome, by_them: bool) {
        let key = format!("disconnect:{}", home.id);
        let said = match by_them {
            true => Entry::hub(key, format!("{} disconnected", home.name))
                .because("Someone there ended the connection. Nothing is shared with them anymore"),
            false => Entry::hub(key, format!("Disconnected from {}", home.name)).by(Doer::now().as_ref()),
        };
        self.0.journal.write(None, said).await;
    }
}

/// Whether this person does it themselves.
fn is_doer(person: &str) -> bool {
    Doer::now().is_some_and(|doer| !doer.is_assistant && doer.person.is_some_and(|doer| doer.to_string() == person))
}

/// What every connected home has to know, so that it can find this one and knows what the two can do together.
const ADDRESS: &str = "The name of this home, its address on the internet, and the version and features of its hub";

fn updates(home: &FromHome) -> Entry {
    Entry::hub(format!("updates:{}", home.id), format!("Sent updates to {}", home.name))
        .because("Keeps what's shared with this home up to date")
        .routine()
}

fn given(home: &FromHome, share: &ShareRow, what: Gave) -> Entry {
    let ShareRow { area, item, label, .. } = share;
    let Gave::File(file, content) = what else {
        return updates(home).sent(&home.name, state_of(area, label, share.access.0));
    };
    let (one, more) = content.words();
    // A single file can be shared, too.
    let what =
        if *item == file.to_string() { label.clone() } else { format!("{} in {}", capital(more), thing(area, label)) };
    Entry::hub(format!("{more}:{}", home.id), format!("Sent {more} to {}", home.name))
        .because("Someone there viewed them")
        .counting(1, one, more)
        .sent(&home.name, format!("{what}{}", content.without()))
}

fn changed(home: &FromHome, area: &str, name: &str, added: Option<Content>, doer: Option<&Doer>) -> Entry {
    let what = thing(area, name);
    match added {
        None => Entry::hub(format!("changes:{}", home.id), format!("Sent changes to {}", home.name))
            .sent(&home.name, format!("Changes to {what}"))
            .routine(),
        Some(content) => {
            let (one, more) = content.words();
            let title = format!("Added {more} to {what}, shared by {}", home.name);
            Entry::hub(format!("added:{}:{area}:{name}:{more}", home.id), title)
                .counting(1, one, more)
                .sent(&home.name, format!("{}{}", capital(more), content.without()))
        }
    }
    .by(doer)
}

fn parcel_to(home: &FromHome, parcel: &Parcel) -> Entry {
    let (id, name) = (home.id, &home.name);
    let said = |key: &str, title: String, what: &str| Entry::hub(format!("{key}:{id}"), title).sent(name, what);
    let in_chats = |what| said("messages", format!("Sent messages to {name}"), what).routine();
    match parcel {
        Parcel::Message => in_chats("Messages and reactions, end-to-end encrypted"),
        Parcel::Attachment => in_chats("Photos and files in chats, end-to-end encrypted"),
        Parcel::Location => in_chats("Live location, end-to-end encrypted"),
        Parcel::Call => {
            let what = "Audio, video and shared screens, end-to-end encrypted";
            said("calls", format!("Joined a call with {name}"), what).counting(1, "call", "calls")
        }
        Parcel::Comment => {
            said("comments", format!("Sent comments to {name}"), "Comments and hearts, with your name").routine()
        }
        Parcel::Visit { page } => {
            let what = format!("Your name, and what you select on the page {page}");
            said("visits", format!("Opened pages from {name}"), &what).routine()
        }
        Parcel::AddOn { page } => {
            let what = format!("A copy of the page {page}, without what is saved on it");
            said("add-ons", format!("Sent a page to {name}"), &what)
        }
        Parcel::FeatureRequest { title } => {
            let what = format!("The feature request “{title}”, without who requested it");
            said("add-ons", format!("Sent a feature request to {name}"), &what)
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::HubKey;

    use super::*;
    use crate::sharing::Granted;

    #[test]
    fn says_what_went_where() {
        let home = FromHome { id: Uuid::nil(), key: HubKey([0; 32]), name: "The Hansens".into() };
        let share = ShareRow {
            id: Uuid::nil(),
            home: home.id,
            area: ALBUMS.into(),
            item: "1".into(),
            label: "Summer".into(),
            by: Uuid::nil(),
            audience: Audience::Private,
            since: jiff::Timestamp::UNIX_EPOCH.into(),
            access: Granted(Access::Read),
            shows: vec![],
        };
        let sent = |entry: Entry| {
            let [sent] = &entry.sent[..] else { panic!("{entry:?}") };
            (entry.title.clone(), sent.to.clone(), sent.what.clone())
        };
        let the_hansens = || "The Hansens".to_owned();
        assert_eq!(
            sent(given(&home, &share, Gave::ItsState)),
            ("Sent updates to The Hansens".into(), the_hansens(), "The list of photos in the album Summer".into())
        );
        assert_eq!(
            sent(given(&home, &share, Gave::File(Uuid::nil(), Content::Photo))),
            (
                "Sent photos to The Hansens".into(),
                the_hansens(),
                "Photos in the album Summer, without the location".into()
            )
        );
        assert_eq!(allowed(CALENDARS, "Football", Access::Busy), "Only the times in the calendar Football");
        assert_eq!(allowed(FILES, "Recipes", Access::Edit), "Recipes, to view and edit");
        assert_eq!(owner(share.audience, share.by), Some(Uuid::nil()));
    }
}
