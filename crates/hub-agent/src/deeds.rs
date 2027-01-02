//! What people do in the app, for the AI.
//!
//! Each deed is a request that the app makes too. The hub answers it for the person the AI works for, by the same rules
//! as if they had pressed the button, so a deed can never do more than they may. What does not belong in here stays
//! with people: passwords, keys, who may sign in, and everything that needs a screen.
//!
//! A new feature adds its lines to [`DEEDS`], and needs a tool of its own only if the AI has to get it in another form.
//! `deeds/left_out.txt` says why the rest is not here. A test compares both with everything that the hub answers, so no
//! feature is left out by mistake.
//!
//! The AI pays for every line that it reads, so it never gets all of them. The first word of a name says to which of the
//! [`PARTS`] a deed belongs, and each part is a tool.

use std::{collections::BTreeMap, sync::Arc};

use bytes::Bytes;
use futures::future::BoxFuture;
use hub_protocol::electricity::Electricity;
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Makes requests to the hub from within.
pub trait Hands: Send + Sync {
    /// Answers with the status and the body, which is null if there is none.
    fn ask(&self, user: Uuid, request: HubRequest) -> BoxFuture<'_, anyhow::Result<(u16, Value)>>;

    /// Gets a file, with the status and what is in it.
    fn fetch(&self, user: Uuid, path: String) -> BoxFuture<'_, anyhow::Result<(u16, Bytes)>>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct HubRequest {
    pub method: &'static str,
    /// With the query, such as `/calendar/find?time_zone=Europe%2FOslo`.
    pub path: String,
    pub body: Option<Value>,
}

/// What a deed means for others, and with that when somebody has to say yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Changes nothing.
    Looks,
    /// Changes something that belongs to the person, and can be taken back.
    Mine,
    /// Changes what others see, and can be taken back, or asks a service on the internet something. Asks once the conversation knows something private.
    Shared,
    /// Cannot be taken back, or lets something leave the home. Always asks.
    Final,
}

/// Who gets to read something new because of a deed, such as a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tells {
    /// It says nothing that anybody could read, such as one that turns a photo.
    Nobody,
    Home,
    /// Everyone at home if what it takes has `true` there.
    HomeIf(&'static str),
    /// Those who see the thing already, which the hub says at this path.
    WhoeverSeesIt(&'static str),
}

#[derive(Clone, Copy)]
pub struct Deed {
    pub name: &'static str,
    pub method: &'static str,
    /// Names in braces, and those after a question mark, are taken from what the AI gives. The ones in braces are ids, or
    /// a plain word if they say so, as in `{area:word}`. `time_zone` is known, and `packing=true` is always the same.
    pub path: &'static str,
    /// What it does, for the AI. How to take it back is in here unless it's `undone`.
    pub about: &'static str,
    /// What to give, in the notation of TypeScript. Empty if nothing.
    pub input: &'static str,
    pub effect: Effect,
    /// Whether the answer is only for this person.
    pub private: bool,
    /// Each thing in the answer says who sees it, and nothing in it is for fewer people than that.
    pub says_who: bool,
    /// Whom it tells something in words of the AI, when what it takes does not say so.
    pub tells: Tells,
    /// How to say who gets to see it, or whatever else it lets them do.
    pub seen_as: &'static str,
    /// Where the hub says who sees it until now. Showing it to anybody else needs a yes.
    pub so_far: Option<&'static str>,
    /// Where the hub says how it is now, if it wants to hear all of it again. The AI only says what should be different.
    pub onto: Option<&'static str>,
    /// Leaves out what the AI does not need.
    pub shorten: Option<fn(Value) -> Value>,
    /// It changes nothing that anybody would want to undo, so the AI may also do it without being asked.
    pub is_harmless: bool,
    /// It only adds something if this is true of what it takes. The hub can undo that, whatever is there already stays as
    /// it is, and nothing comes in from the internet later because of it. So the AI may also do it when nobody asked for
    /// exactly this, such as because of a mail. Whether others may see it is a question of its own.
    pub adds: Option<fn(&Map<String, Value>) -> bool>,
    /// `changes.undo` takes it back.
    pub undone: bool,
}

const fn deed(
    name: &'static str,
    method: &'static str,
    path: &'static str,
    effect: Effect,
    input: &'static str,
    about: &'static str,
) -> Deed {
    let is_harmless = matches!(effect, Effect::Looks);
    Deed {
        name,
        method,
        path,
        about,
        input,
        effect,
        private: true,
        says_who: false,
        tells: Tells::Nobody,
        seen_as: "Visible to",
        so_far: None,
        onto: None,
        shorten: None,
        is_harmless,
        adds: None,
        undone: false,
    }
}

impl Deed {
    /// Whether it lets somebody in for good, or a program or another home. A browser is no place to say yes to that.
    pub fn is_lasting(&self) -> bool {
        let path = self.path.split('?').next().unwrap_or_default();
        self.effect == Final && hub_web::is_lasting(self.method, &format!("/v1{path}"))
    }

    /// Everybody at home gets the same answer.
    const fn open(self) -> Self {
        Self { private: false, ..self }
    }

    const fn says_who(self) -> Self {
        Self { says_who: true, ..self }
    }

    const fn tells(self, tells: Tells) -> Self {
        Self { tells, ..self }
    }

    const fn says(self, seen_as: &'static str) -> Self {
        Self { seen_as, ..self }
    }

    const fn so_far(self, path: &'static str) -> Self {
        Self { so_far: Some(path), ..self }
    }

    const fn onto(self, path: &'static str) -> Self {
        Self { onto: Some(path), ..self }
    }

    const fn shortened(self, by: fn(Value) -> Value) -> Self {
        Self { shorten: Some(by), ..self }
    }

    const fn undone(self) -> Self {
        Self { undone: true, ..self }
    }

    const fn harmless(self) -> Self {
        Self { is_harmless: true, ..self }
    }

    const fn adds(self) -> Self {
        self.adds_if(|_| true)
    }

    const fn adds_if(self, adds: fn(&Map<String, Value>) -> bool) -> Self {
        Self { adds: Some(adds), ..self }
    }

    /// What nobody has written down here could do something else, so it counts only without that.
    pub fn only_adds(&self, input: &Map<String, Value>) -> bool {
        self.adds.is_some_and(|adds| adds(input)) && input.keys().all(|name| self.takes(name))
    }

    /// Whether this is one of the things to give, and not only a part of one.
    pub fn takes(&self, name: &str) -> bool {
        given_names(self.input).any(|given| given == name)
    }

    /// What says who sees something, or takes the place of everything else, has to be what the hub goes by as well. It leaves
    /// out what it does not know, so otherwise somebody could be asked about one thing and get another.
    pub fn check(&self, input: &Map<String, Value>) -> Result<(), String> {
        for name in SEEN_BY.into_iter().chain([BODY]) {
            if input.contains_key(name) && !self.takes(name) {
                let why = if name == BODY {
                    "Give each thing by its own name"
                } else {
                    "Who sees it is decided where it is kept, so leave that out"
                };
                return Err(format!("{} does not take {name}. {why}", self.name));
            }
        }
        Ok(())
    }
}

/// Where the input says who gets to see something.
pub const SEEN_BY: [&str; 2] = ["audience", "space"];

/// What the hub gets instead of an object with everything else, such as a date.
const BODY: &str = "body";

/// The names of what to give, from the notation of TypeScript. What is inside of another thing is left out.
fn given_names(input: &'static str) -> impl Iterator<Item = &'static str> {
    let (mut depth, mut starts, mut rest) = (0, false, input);
    std::iter::from_fn(move || {
        loop {
            let first = rest.chars().next()?;
            // Words and examples between quotes, and remarks.
            let quoted = match first {
                '"' => Some(rest[1..].find('"').map_or(rest.len(), |end| end + 2)),
                '/' if rest.starts_with("/*") => Some(rest.find("*/").map_or(rest.len(), |end| end + 2)),
                _ => None,
            };
            if let Some(end) = quoted {
                rest = &rest[end..];
                continue;
            }
            let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
            if starts && is_name(first) {
                let (name, after) = rest.split_at(rest.find(|c| !is_name(c)).unwrap_or(rest.len()));
                (starts, rest) = (false, after);
                // Anything else is a sentence.
                if after.trim_start().starts_with(['?', ':', ',', '}']) {
                    return Some(name);
                }
                continue;
            }
            match first {
                '{' | '[' | '(' => depth += 1,
                '}' | ']' | ')' => depth -= 1,
                _ => {}
            }
            starts = depth == 1 && (matches!(first, '{' | ',') || starts && first.is_whitespace());
            rest = &rest[first.len_utf8()..];
        }
    })
}

use Effect::{Final, Looks, Mine, Shared};

/// Whether what is in a new calendar comes from people here or from the hub, and not from an address that somebody else
/// could have chosen.
fn is_filled_at_home(calendar: &Map<String, Value>) -> bool {
    let content = calendar.get("content").filter(|content| !content.is_null());
    content.is_none_or(|content| {
        matches!(content["type"].as_str(), Some("events" | "combined" | "special_days" | "holidays"))
    })
}

/// The deeds about one thing, which are a tool of their own.
pub struct Part {
    pub tool: &'static str,
    /// Finishes the sentence “Does what people do in the app with …”.
    pub about: &'static str,
    /// The first words of the names.
    names: &'static [&'static str],
}

pub const PEOPLE: usize = part("use_people");
pub const CALENDARS: usize = part("use_calendars");
pub const POSTS: usize = part("use_posts");
pub const PHOTOS: usize = part("use_photos");
pub const SHARING: usize = part("use_sharing");
pub const PLACES: usize = part("use_places");
pub const HISTORY: usize = part("use_history");
pub const LETTERS: usize = part("use_letters");
pub const MAILBOXES: usize = part("use_mailboxes");
pub const HOUSE: usize = part("use_house");
pub const ROOMS: usize = part("use_rooms");
pub const ELECTRICITY: usize = part("use_electricity");
pub const APP: usize = part("use_app");
pub const HUB: usize = part("use_hub");
pub const ASSISTANT: usize = part("use_assistant");
pub const TO_DOS: usize = part("use_to_dos");
pub const GROUPS: usize = part("use_groups");

/// Where the part with this tool is. It's found while the hub is built, so a new part doesn't move the others.
const fn part(tool: &str) -> usize {
    let mut at = 0;
    while at < PARTS.len() {
        if is_same(PARTS[at].tool.as_bytes(), tool.as_bytes()) {
            return at;
        }
        at += 1;
    }
    panic!("no part has this tool")
}

const fn is_same(one: &[u8], other: &[u8]) -> bool {
    let mut at = 0;
    while at < one.len() && at < other.len() && one[at] == other[at] {
        at += 1;
    }
    at == one.len() && at == other.len()
}

pub const PARTS: [Part; 17] = [
    Part {
        tool: "use_people",
        about: "the people at home, everyone else they know, and organizations",
        names: &["people", "contacts"],
    },
    Part {
        tool: "use_calendars",
        about: "whole calendars, and guests who come to an event",
        names: &["calendars", "guests"],
    },
    Part { tool: "use_posts", about: "notes on the wall and posts", names: &["wall", "posts"] },
    Part {
        tool: "use_photos",
        about: "single photos, how photos are organized, reading documents for the wiki, and the trash",
        names: &["photos", "photo_sources", "files"],
    },
    Part {
        tool: "use_sharing",
        about: "what others see, at home, in other homes and with a link",
        names: &["share", "homes"],
    },
    Part { tool: "use_places", about: "the weather and addresses", names: &["weather", "places"] },
    Part {
        tool: "use_history",
        about: "what happened and what was changed",
        names: &["activity", "changes", "restore_points"],
    },
    Part { tool: "use_letters", about: "letters that the hub has read", names: &["letters"] },
    Part { tool: "use_mailboxes", about: "mailboxes and drafts", names: &["mail"] },
    Part { tool: "use_house", about: "the devices in the house and plugins", names: &["house", "plugins"] },
    Part {
        tool: "use_rooms",
        about: "rooms and floors, what keeps them warm, scenes, and weekly schedules of devices",
        names: &["rooms"],
    },
    Part {
        tool: "use_electricity",
        about: "what electricity costs, and which device uses it",
        names: &["electricity"],
    },
    Part {
        tool: "use_app",
        about: "the app itself: its pages, feature requests, Home, the background, notices, projects and muted chats",
        names: &["app", "features", "home", "background", "notices", "projects", "chats"],
    },
    Part {
        tool: "use_hub",
        about: "the hub: its name, updates, backups, reaching it from anywhere, signed-in devices, computers and \
                who can use them, connected accounts, apps and connectors",
        names: &["hub", "backups", "devices", "accounts", "apps", "connectors"],
    },
    Part {
        tool: "use_assistant",
        about: "you: your name, which models you use and what they cost, how much you do without being asked, your \
                conversations, and websites where you are signed in",
        names: &["assistant", "conversations", "websites"],
    },
    Part {
        tool: "use_to_dos",
        about: "to-dos and lists of people, such as for packing or shopping. A to-do can lead back to an email, a letter, \
                an event, a file, a message or anything else in the app",
        names: &["to_dos"],
    },
    Part { tool: "use_groups", about: "groups of people at home", names: &["groups"] },
];

impl Part {
    fn has(&self, deed: &Deed) -> bool {
        self.names.contains(&deed.name.split('.').next().unwrap_or_default())
    }

    /// One line for each, for the description of the tool.
    pub fn list(&self) -> String {
        let lines = DEEDS.iter().filter(|deed| self.has(deed)).map(|deed| {
            let input = if deed.input.is_empty() { String::new() } else { format!(" {}", deed.input) };
            let undo = if deed.undone { " (undo)" } else { "" };
            let about = if deed.about.is_empty() { String::new() } else { format!(": {}", deed.about) };
            format!("- {}{input}{undo}{about}", deed.name)
        });
        lines.collect::<Vec<_>>().join("\n")
    }
}

/// Whether this tool does what is in one of the [`PARTS`].
pub fn is_part(tool: &str) -> bool {
    PARTS.iter().any(|part| part.tool == tool)
}

pub static DEEDS: &[Deed] = &[
    // People
    deed("people.list", "GET", "/people", Looks, "", "Everyone at home, and who has an account.").open(),
    deed(
        "people.add",
        "POST",
        "/people",
        Shared,
        "{ name: string }",
        "Adds someone who lives here and has no account, such as a child. Everyone at home sees them. Anyone else, such as \
         a colleague, a friend or a doctor, goes into contacts.add. If they are in contacts.find already, use \
         people.at_home instead.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "people.at_home",
        "PUT",
        "/people/{id}/at-home",
        Shared,
        "{ id: id from contacts.find or people.list, at_home: boolean }",
        "Says that someone lives here now, or no longer does. They stay the same person, with everything that is about \
         them. Everyone at home sees whoever lives here. Someone with an account can only move out once it is removed. \
         Undo it with the opposite.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "people.rename",
        "PUT",
        "/people/{id}/name",
        Shared,
        "{ id, name: string }",
        "Undo it with the old name.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "people.birthday",
        "PUT",
        "/people/{id}/birthday",
        Shared,
        "{ id, body: \"2019-05-17\" | null }",
        "Their birthday, which the calendar shows every year.",
    )
    .tells(Tells::Home)
    .open(),
    deed("people.remove", "DELETE", "/people/{id}", Final, "{ id }", "Only for someone without an account.").open(),
    deed(
        "people.ways",
        "PUT",
        "/people/{id}/ways",
        Shared,
        "{ id, phones?: [{ label: \"Mobile\", value: \"+47 900 00 000\" }], emails?, addresses?, links?: the same way }",
        "How to reach someone who lives here, for everyone at home. Give all of it, because it replaces what is there. \
         people.list shows it.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "people.invite",
        "POST",
        "/people/{id}/invite",
        Final,
        "{ id, is_child: boolean /* whether their parents go on looking after them */ }",
        "Makes a link with which someone who lives here creates their own account. Whoever has the link can use it once.",
    ),
    deed(
        "contacts.find",
        "GET",
        "/contacts/find?text",
        Looks,
        "{ text?: string /* words from the name, the description or an address */ }",
        "Everyone they know who doesn't live here, and organizations such as a dentist, a school or a plumber: how to \
         reach them, who belongs to which organization, who added them and who can see each.",
    )
    .says_who(),
    deed(
        "contacts.add",
        "POST",
        "/contacts",
        Shared,
        "{ audience: \"private\" | \"home\" | names of the others, is?: \"organization\", name: string, about?: \"Works with me at the clinic\", birthday?: \"1990-05-04\", hours?: \"Mon–Fri 08:00–16:00\", phones?: [{ label: \"Work\", value: \"+47 22 33 44 55\" }], emails?, addresses?, links?: the same way }",
        "Adds someone who doesn't live here, or an organization: whatever is no person but can be reached, such as a \
         doctor's office, a school, a club, a plumber, a shop or an authority. Look first whether it is there. Someone \
         who works there is a person of their own, see contacts.belongs. Whoever someone knows from work or elsewhere is \
         private, until they share them. An organization is for home if the family deals with it, such as the dentist, \
         the school or the power company. It is private if that someone deals with it is personal, such as a clinic for \
         an illness, or if you only know of it from something private. If the phone number, the address or the hours are \
         missing, get them from its own website, and tell the person where they are from. Never guess one. Undo it with \
         contacts.delete.",
    )
    .says_who(),
    deed(
        "contacts.change",
        "PUT",
        "/contacts/{id}",
        Shared,
        "{ id, audience, and what should be different of what contacts.add takes }",
        "Give the audience it has now, or the one it should have. What is left out stays, and a list is replaced as a \
         whole. Only whoever added a contact can hide it from others. What someone keeps privately about them stays \
         private when they are shared. Undo it with the old values.",
    )
    .says_who()
    .so_far("/contacts/{id}"),
    deed("contacts.delete", "DELETE", "/contacts/{id}", Shared, "{ id }", "").undone(),
    deed(
        "contacts.belongs",
        "PUT",
        "/contacts/{id}/people/{person}",
        Shared,
        "{ id: id of the organization, person: id of someone at home or from contacts.find, role?: \"teacher\" }",
        "Says that someone belongs to an organization, such as a teacher or a child to a school, and what they do there. \
         Only those who can see both of them see it. Undo it with contacts.leaves.",
    ),
    deed(
        "contacts.leaves",
        "DELETE",
        "/contacts/{id}/people/{person}",
        Shared,
        "{ id: id of the organization, person: id }",
        "Says that someone doesn't belong to an organization any more. Undo it with contacts.belongs.",
    ),
    deed(
        "contacts.pictures",
        "GET",
        "/contacts/pictures",
        Looks,
        "",
        "Who of those in contacts.find has a picture, and where it is from. All others are shown with their initials.",
    ),
    deed(
        "contacts.picture",
        "PUT",
        "/contacts/{id}/picture/found",
        Shared,
        "{ id, page: address of a page about them, picture?: address of one of the pictures on it, called?: the name on the page if it is another one }",
        "Gives someone from contacts.find a picture that you found on the web, if someone asked for one. The page has to be about exactly \
         this person, such as the team page of where they work or their own website. Many people have the same name: \
         unless something else that you know about them is on the page too, such as where they work, link the page \
         and ask if it's them first. It never replaces a picture that someone chose. For an organization, add its website with \
         contacts.change instead, and the hub gets the logo from there. Undo it with contacts.remove_picture.",
    ),
    deed(
        "contacts.remove_picture",
        "DELETE",
        "/contacts/{id}/picture",
        Final,
        "{ id }",
        "Takes away the picture that someone from contacts.find has now. One that someone chose is gone for good.",
    ),
    deed(
        "contacts.known",
        "PUT",
        "/contacts/known",
        Mine,
        "{ address?: string, who?: { known: id } | { new: { id: a new UUID, name: string } }, relation?: \"mother\" }",
        "Says whose an email address is, and what they are to the person. Only the person sees it. Someone new is \
         private too.",
    ),
    deed(
        "contacts.import",
        "POST",
        "/contacts/import",
        Shared,
        "{ audience: \"private\" | \"home\" | names of the others, text: string /* vCards, one after the other */ }",
        "Adds everyone in a vCard file at once, and leaves out those who are there already.",
    ),
    deed(
        "groups.list",
        "GET",
        "/circles",
        Looks,
        "",
        "The groups that this person shares something with, with their ids. What is in one is seen by all of them, and the \
         others at home cannot tell that it exists.",
    ),
    deed(
        "groups.add",
        "POST",
        "/circles",
        Mine,
        "{ name?: string, people: ids of the others, from people.list, groups?: ids of groups, from groups.list, only without a name }",
        "With a name, a new group: it gets its own chat, files, photos, calendars and wiki, and everyone in it is told. \
         Without a name, only the space for exactly these people and groups, for sharing something with them once. \
         Whoever joins one of these groups later sees it, too. Nobody sees anything because of that until something is \
         put into it. Undo a new group with groups.delete.",
    ),
    deed(
        "groups.change",
        "PUT",
        "/circles/{id}",
        Final,
        "{ id, name: string, people: ids of everyone in it from then on }",
        "Renames a group, or changes who is in it. Whoever comes in sees all files, photos, events and pages that are \
         there already, also what is shared with the group and others together, and only new messages in its chat. Its \
         chat follows automatically.",
    ),
    deed(
        "groups.delete",
        "DELETE",
        "/circles/{id}",
        Final,
        "{ id }",
        "Deletes a group for everyone in it, with its chat, files, photos, calendars and wiki. Anyone who was in it can \
         restore it for 30 days. Undo it with groups.restore.",
    ),
    deed("groups.deleted", "GET", "/circles/deleted", Looks, "", "The deleted groups that this person can restore."),
    deed("groups.restore", "POST", "/circles/{id}/restore", Shared, "{ id }", "Restores a deleted group with everything in it."),
    // The assistant itself
    deed("assistant.rename", "PUT", "/assistant/name", Shared, "{ name: string }", "What the whole family calls you.")
        .tells(Tells::Home)
        .open(),
    deed(
        "assistant.models",
        "GET",
        "/ai/uses",
        Looks,
        "",
        "Which model does which kind of work for this person and for the home, who chose it, and about how many dollars a \
         hundred messages with each cost.",
    ),
    deed(
        "assistant.choose_model",
        "PUT",
        "/ai/uses",
        Mine,
        "{ what: a kind of work from assistant.models, model: string | null /* null for the choice of the home */ }",
        "Another model for one kind of work, only for this person. Undo it with the old one.",
    ),
    deed(
        "assistant.choose_home_model",
        "PUT",
        "/ai/uses/home",
        Final,
        "{ what: a kind of work from assistant.models, model: string | null /* null for the usual one */ }",
        "The same for everyone who has not chosen another one, and for what people share. Undo it with the old one. Only for \
         administrators.",
    ),
    deed(
        "assistant.chat_models",
        "GET",
        "/chats/{id}/ai/model",
        Looks,
        "{ id: id of a chat }",
        "Which model the assistant uses in a chat between people, who chose that, which providers get to read the messages, \
         and what else there is. The home pays for all of them.",
    ),
    deed(
        "assistant.choose_chat_model",
        "PUT",
        "/chats/{id}/ai/model",
        Final,
        "{ id: id of a chat, model: string | null /* null for the choice of the home */ }",
        "Another model for the assistant in one chat between people. Everyone in the chat sees who changed it. Undo it with \
         the old one.",
    ),
    deed(
        "assistant.choose_chat_effort",
        "PUT",
        "/chats/{id}/ai/effort",
        Shared,
        "{ id: id of a chat, effort: \"low\" | \"medium\" | \"high\" | \"highest\" | null /* null for the usual effort of the model */ }",
        "How hard the assistant thinks in one chat between people.",
    ),
    deed(
        "assistant.model",
        "PUT",
        "/ai/model",
        Mine,
        "{ model: string | null /* null for the choice of the home */ }",
        "The model for everything that you do for this person. conversations.change is for only one conversation.",
    ),
    deed(
        "assistant.effort",
        "PUT",
        "/ai/effort",
        Mine,
        "{ effort: \"low\" | \"medium\" | \"high\" | \"highest\" | null /* null for the usual effort of each model */ }",
        "How hard you think about everything that this person says. More takes longer and costs more. conversations.change \
         is for only one conversation.",
    ),
    deed(
        "assistant.autonomy",
        "PUT",
        "/ai/autonomy",
        Final,
        "{ level: \"only_when_asked\" | \"suggests\" | \"helps_out\" | \"works_freely\", areas?: { [area]: level } }",
        "How much the assistant does without being asked: in everything, and in the areas that have a level of their own, \
         which are plans, files and mail/{id of a mailbox}. Give all of them, as assistant.suggestions shows them.",
    ),
    deed(
        "assistant.area_autonomy",
        "PUT",
        "/ai/autonomy/area",
        Final,
        "{ topic: \"plans\" | \"files\" | \"mail/{id of a mailbox}\", level: \"only_when_asked\" | \"suggests\" | \"helps_out\" | \"works_freely\" | null }",
        "The same for one area only. null is as in everything else. In a mailbox, suggests means that the assistant reads \
         and summarizes new email, and works_freely that it handles each new email by itself and only notifies the person \
         when it matters. How they want that goes into their wiki, as instructions for this topic.",
    ),
    deed(
        "assistant.household_autonomy",
        "PUT",
        "/ai/autonomy/household",
        Final,
        "{ shared: { level, areas }, most: level }",
        "The same as assistant.autonomy for what everyone shares, with the areas plans, files, messages and devices, and \
         the most that anyone can choose. Only for administrators.",
    ),
    deed(
        "assistant.handling",
        "GET",
        "/ai/handling?topic",
        Looks,
        "{ topic: \"mail/{id of a mailbox}\" }",
        "Whether the assistant handles what comes in there by itself, such as new email, what became of each, and why.",
    ),
    deed(
        "assistant.suggestions",
        "GET",
        "/ai/ideas",
        Looks,
        "",
        "What the assistant has noticed or done without being asked, what people answered, and how much it does now.",
    ),
    deed(
        "assistant.permissions",
        "GET",
        "/ai/permissions",
        Looks,
        "",
        "What the person has allowed the assistant from now on, with the keys.",
    ),
    deed(
        "assistant.forget_permission",
        "POST",
        "/ai/permissions/remove",
        Mine,
        "{ key: string }",
        "The assistant asks again for what one of assistant.permissions allows.",
    ),
    deed(
        "assistant.spending",
        "GET",
        "/ai/spending",
        Looks,
        "",
        "What the models have cost the home each month, by model, kind of work and person. Only for administrators.",
    ),
    deed("assistant.own_spending", "GET", "/ai/own/spending", Looks, "", "The same for what this person has used."),
    deed(
        "assistant.settings",
        "GET",
        "/ai/settings",
        Looks,
        "",
        "How the models of the home are set up: providers, models, their ranking, stand-ins, web search and limits. Only for administrators.",
    ),
    deed(
        "assistant.change_settings",
        "PUT",
        "/ai/settings",
        Final,
        "{ what should be different of what assistant.settings shows, such as uses, ranking /* names, the best first */, standins, small_model, daily_tokens or people_dollars }",
        "Changes how the models are set up for the whole home. A list is replaced as a whole. Keys stay as they are, and \
         new ones are up to people. Only for administrators.",
    )
    .onto("/ai/settings"),
    deed(
        "conversations.change",
        "PATCH",
        "/ai/conversations/{id}",
        Mine,
        "{ id, title?: string, archived?: boolean, model?: string /* empty for the usual one */, effort?: \"low\" | \"medium\" | \
         \"high\" | \"highest\" | null /* how hard it thinks, null for the usual effort of the model */ }",
        "Renames or archives a conversation of the person with the assistant, or takes another model or effort for it. Undo \
         it with the old values.",
    ),
    deed(
        "conversations.helpers",
        "GET",
        "/ai/conversations/{id}/helpers",
        Looks,
        "{ id }",
        "The helpers of a conversation: what each one does right now, its model and effort, how long it has worked, and what \
         that cost in dollars.",
    ),
    deed(
        "conversations.team",
        "GET",
        "/ai/conversations/{id}/team",
        Looks,
        "{ id }",
        "A conversation with its helpers and the other conversations that it exchanged messages with: when each of them \
         thought, used which tools, waited for the person or wrote to another one.",
    ),
    deed(
        "conversations.at_work",
        "GET",
        "/ai/at-work",
        Looks,
        "",
        "The same for all conversations with work that goes on now or ended within the last hour, also for scheduled tasks.",
    ),
    deed(
        "conversations.stop",
        "POST",
        "/ai/conversations/{id}/stop",
        Mine,
        "{ id }",
        "Stops what the assistant or a helper does in a conversation right now. What it did until then stays.",
    ),
    deed(
        "conversations.delete",
        "DELETE",
        "/ai/conversations/{id}?with_memories",
        Mine,
        "{ id, with_memories?: boolean }",
        "Deletes a conversation of the person with the assistant. What was made in it stays, and so does what you remember \
         from it, unless with_memories is true.",
    )
    .undone(),
    deed(
        "websites.list",
        "GET",
        "/ai/websites",
        Looks,
        "",
        "Websites on which the person has signed in for the assistant.",
    ),
    deed(
        "websites.sign_out",
        "DELETE",
        "/ai/websites/{id}",
        Final,
        "{ id }",
        "Signs the assistant out of a website. Signing in again is up to the person.",
    ),
    // What happened, and what everybody changed
    deed(
        "activity.list",
        "GET",
        "/activity?time_zone&before&show",
        Looks,
        "{ show?: \"everything\" | \"people\" | \"assistant\" | \"hub\" | \"outside\", before?: string /* next of the last answer, for older ones */ }",
        "Everything that happened in the last 30 days, the newest first: what people changed, what you did, why, what you looked at and with which model, and what the hub does automatically. outside is only what was sent outside of the home, and to whom. The person sees the same on the page Activity.",
    ),
    deed(
        "changes.list",
        "GET",
        "/changes?time_zone&before",
        Looks,
        "{ before?: string /* next of the last answer, for older ones */ }",
        "Who changed what in the last 30 days, the newest first, whether it was a person or you: events, tasks, contacts, people, places, pages and everything else in the databases. Mail, files, photos, posts, messages and the wiki are not in it.",
    ),
    deed("changes.open", "GET", "/changes/{id}?time_zone", Looks, "{ id }", "Everything that one change changed, if changes.list says that there is more."),
    deed(
        "changes.undo",
        "POST",
        "/changes/{id}/undo",
        Shared,
        "{ id }",
        "Undoes everything of one change of changes.list. What someone has changed since stays, and stayed says how much that is. Take it back with changes.redo.",
    ),
    deed("changes.redo", "POST", "/changes/{id}/redo", Shared, "{ id }", "Does again what someone has undone."),
    // Chats
    deed(
        "chats.options",
        "PUT",
        "/chats/{id}/options",
        Mine,
        "{ id: id of a chat, pinned: boolean, mute?: \"always\" | { until: \"2026-01-31T08:00:00Z\" } }",
        "Keeps a chat at the top for the person, and says nothing about new messages in it for a while or for good. What \
         is left out is off.",
    ),
    // The app itself
    deed(
        "app.pages",
        "GET",
        "/arrangement/pages",
        Looks,
        "",
        "All pages of the app with their keys, in the order that the app shows them.",
    ),
    deed(
        "app.change",
        "POST",
        "/customizations",
        Shared,
        "{ pages?: { [key]: { hidden?: boolean, name?: string /* empty for the usual one */, icon?: string } }, order?: string[] /* keys of the pages that come first; the others stay in their order after them */, reset?: boolean /* back to how the app came */, for_everyone?: boolean, why: string }",
        "Puts the pages in the order that the app shows them, and hides or renames them, for this person or for everyone, which only administrators can do. The keys are in app.pages. Every app follows at once. Take it back with app.undo and the id in the answer.",
    )
    .tells(Tells::HomeIf("for_everyone")),
    deed(
        "app.changes",
        "GET",
        "/customizations",
        Looks,
        "",
        "Everything that was changed about the app, the newest first: pages, screens, additions and rules, with who did it and why.",
    ),
    deed(
        "app.undo",
        "POST",
        "/customizations/{id}/undo",
        Shared,
        "{ id }",
        "Undoes one change of app.changes. Take it back with app.restore.",
    ),
    deed(
        "app.restore",
        "POST",
        "/customizations/{id}/restore",
        Shared,
        "{ id }",
        "Does an undone change again, or brings back this version of a screen.",
    ),
    // Feature requests, which request_feature adds
    deed(
        "features.list",
        "GET",
        "/features",
        Looks,
        "",
        "What is missing in the app and was requested, with what became of it. The person sees it in Settings > Customize and can take a request to GitHub there. Only they can do that, because it is public.",
    ),
    deed(
        "features.change",
        "PUT",
        "/features/{id}",
        Shared,
        "{ id, title?: string, missing?: string, idea?: string }",
        "Changes the text of a feature request. No private details in it.",
    ).undone()
    .tells(Tells::WhoeverSeesIt("/features/{id}"))
    .onto("/features/{id}"),
    deed(
        "features.settle",
        "PUT",
        "/features/{id}/state",
        Shared,
        "{ id, state: \"open\" | \"done\" | \"declined\" }",
        "Marks a feature request as done, such as when you have built it, or opens it again.",
    )
    .tells(Tells::WhoeverSeesIt("/features/{id}")),
    deed("features.delete", "DELETE", "/features/{id}", Shared, "{ id }", "").undone(),
    // Projects
    deed(
        "projects.remove",
        "DELETE",
        "/ai/projects/{id}",
        Shared,
        "{ id }",
        "Deletes a project. Its conversations stay, and so does everything that belongs to it.",
    )
    .undone(),
    // Calendars
    deed(
        "calendars.list",
        "GET",
        "/calendars",
        Looks,
        "",
        "All calendars with their ids and versions, and where their events come from.",
    )
    .says_who(),
    deed(
        "calendars.find",
        "POST",
        "/calendar/find?time_zone",
        Shared,
        "{ text: string }",
        "Finds out what an address of a calendar on the internet leads to, before you add it.",
    )
    .open(),
    deed(
        "calendars.special_days",
        "GET",
        "/calendar/special-days?time_zone",
        Looks,
        "",
        "The catalogue of moon phases, feasts of all cultures and other days, with their ids.",
    )
    .open(),
    deed(
        "calendars.add",
        "POST",
        "/calendars",
        Shared,
        "{ audience: \"home\" | \"private\" | names of the others, name: string, description?: string, color: \"#0088FF\" (blue) or \
         another of the app: #FF383C red, #FF8D28 orange, #FFCC00 yellow, #34C759 green, #00C8B3 mint, #00C3D0 teal, \
         #00C0E8 cyan, #6155F5 indigo, #CB30E0 purple, #FF2D55 pink, #AC7F5E brown, #8E8E93 gray, icon?: one emoji, content?: \
         { type: \"events\" } | { type: \"followed\", address: string } | { type: \"combined\", calendars: id[] } | \
         { type: \"special_days\", days: id[] } | { type: \"holidays\", country?: \"NO\", region?: string } }",
        "Undo it with calendars.delete.",
    )
    .adds_if(is_filled_at_home),
    deed(
        "calendars.change",
        "PUT",
        "/calendars/{id}",
        Shared,
        "{ id, version: number, and everything calendars.add takes except for audience }",
        "Give all of it as calendars.list shows it, with what should be different. Undo it the same way.",
    )
    .tells(Tells::WhoeverSeesIt("/shares/calendars/{id}")),
    deed(
        "calendars.delete",
        "DELETE",
        "/calendars/{id}",
        Shared,
        "{ id }",
        "With all events in it. One of an account has to be connected again.",
    )
    .undone(),
    deed(
        "calendars.of_account",
        "GET",
        "/calendar/accounts/{id}/calendars",
        Looks,
        "{ id: id of an account, from accounts.list }",
        "The calendars that are in a connected account, such as Google, with their addresses.",
    ),
    deed(
        "calendars.connect",
        "POST",
        "/calendar/accounts/{id}/calendars",
        Shared,
        "{ id: id of an account, audience: \"private\" | \"home\" | names of the others, addresses: string[] }",
        "Shows calendars of a connected account in the hub. Changes go both ways. Undo it with calendars.delete.",
    ),
    deed(
        "guests.add",
        "PUT",
        "/calendar/events/{id}/guests/{contact}",
        Shared,
        "{ id: id of the event, contact: id from contacts.find }",
        "Adds someone who doesn't live here to an event that is there already. Of one that repeats, it is every time. Only \
         those who can see both the event and the contact see that they come. For people at home, use save_event instead. Undo it with \
         guests.remove.",
    )
    .says_who()
    .tells(Tells::WhoeverSeesIt("/calendar/events/{id}/guests/{contact}")),
    deed(
        "guests.remove",
        "DELETE",
        "/calendar/events/{id}/guests/{contact}",
        Shared,
        "{ id: id of the event, contact: id }",
        "Undo it with guests.add.",
    )
    .says_who()
    .tells(Tells::WhoeverSeesIt("/calendar/events/{id}/guests/{contact}")),
    deed(
        "guests.reply",
        "PUT",
        "/calendar/events/{id}/guests/{contact}/reply",
        Shared,
        "{ id: id of the event, contact: id, body: \"waiting\" | \"yes\" | \"maybe\" | \"no\" }",
        "Notes whether a guest comes, for those who see the event. Nothing is sent to the guest. Undo it with the old reply.",
    )
    .tells(Tells::WhoeverSeesIt("/calendar/events/{id}/guests/{contact}")),
    // What the hub noticed
    deed(
        "notices.list",
        "GET",
        "/notices?time_zone",
        Looks,
        "",
        "What is the matter for the person in the days ahead, the most important first: conflicts, nobody free to pick up a child, documents to review, overdue chores. Do not tell others what is private.",
    ),
    deed(
        "notices.press",
        "POST",
        "/notices/press?time_zone",
        Shared,
        "{ id, with: what is in `touch` of one of its presses }",
        "Does what a button on a notice does. What it answers under `back` undoes it with notices.take_back.",
    ),
    deed(
        "notices.take_back",
        "POST",
        "/notices/take-back?time_zone",
        Shared,
        "{ id, with: what notices.press answered under `back` }",
        "Undoes what a press did.",
    ),
    deed(
        "notices.wave_off",
        "POST",
        "/notices/wave-off?time_zone",
        Mine,
        "{ id }",
        "Leaves one notice out from now on. Undo it with notices.bring_back.",
    ),
    deed(
        "notices.bring_back",
        "POST",
        "/notices/bring-back?time_zone",
        Mine,
        "{ id }",
        "Shows a notice again that was waved off.",
    ),
    deed("notices.kinds", "GET", "/notices/kinds", Looks, "", "Which sorts of notices there are, and which the person wants."),
    deed(
        "notices.want",
        "PUT",
        "/notices/kinds",
        Mine,
        "{ kind: string, wanted: boolean }",
        "Whether the person wants to hear of a sort of notice at all. Only when they say so.",
    ),
    // To-dos. The tables behind the page To-do are also there for change_data.
    deed(
        "to_dos.lists",
        "GET",
        "/to-dos/lists?packing=true",
        Looks,
        "",
        "The lists that the person can add to, what is open on each, and who can see it.",
    )
    .says_who()
    .shortened(lists),
    deed(
        "to_dos.make_list",
        "POST",
        "/to-dos/lists",
        Shared,
        "{ audience: \"home\" | \"private\" | names of the others, name: string, kind?: \"tasks\" | \"shopping\" | \"packing\", \
         tasks?: (string | { name: string, due?, notes?, who? } as to_dos.add takes them)[], event?: id of the trip in the \
         calendar, for a packing list, starts?: \"2027-01-14\", ends?: the days of a trip that is not in the calendar }",
        "Makes a list with everything that is on it, for whatever they tick off.",
    ).undone()
    .adds(),
    deed(
        "to_dos.list",
        "GET",
        "/to-dos?kind&id",
        Looks,
        "{ kind?: \"mail\" | \"paper\" | \"event\" | \"file\" | \"post\" | \"conversation\" | \"chat\" | \"person\", id? }",
        "Everything on the lists that the person can see, or only what there is to do because of an email conversation, a \
         letter, an event, a file, a post or a note, a chat between people, a conversation with you or a person. Without an id, \
         it is about all of that kind.",
    ),
    deed(
        "to_dos.add",
        "POST",
        "/to-dos",
        Shared,
        "{ list: id, name: \"Pay the invoice\", due?: \"2027-01-14\", notes?: string, who?: id of the person who does it, \
         source?: { thing: { kind, id } as to_dos.list takes it, title: what people know it by, such as the subject, \
         audience: \"private\" | \"home\" | the one of a group /* who can open it */ } }",
        "Adds a task that leads back to its source, and shows it there too. Whoever can't open the source doesn't hear of \
         it. Undo it with to_dos.remove.",
    )
    .tells(Tells::WhoeverSeesIt("/to-dos/lists/{list}"))
    .adds(),
    deed(
        "to_dos.tick",
        "POST",
        "/to-dos/{id}/tick",
        Shared,
        "{ id, is_done: boolean }",
        "Checks a task off, or opens it again.",
    )
    .tells(Tells::WhoeverSeesIt("/to-dos/{id}")),
    deed(
        "to_dos.judge",
        "POST",
        "/to-dos/{id}/judge",
        Mine,
        "{ id, is_wrong: boolean }",
        "Takes a task off the list that the hub found by itself and that is nothing to do, and the hub learns from it. \
         Undo it with is_wrong: false.",
    ),
    deed("to_dos.remove", "DELETE", "/to-dos/{id}", Shared, "{ id }", "Removes a task.").undone()
        .tells(Tells::WhoeverSeesIt("/to-dos/{id}")),
    // Letters
    deed(
        "letters.list",
        "GET",
        "/papers",
        Looks,
        "",
        "Letters, invoices and invitations that the hub has read for the person, and what it proposes to add because of \
         them. read_letter shows one with its buttons.",
    ),
    deed(
        "letters.dismiss",
        "POST",
        "/papers/{id}/{proposal}/dismiss",
        Mine,
        "{ id, proposal: id }",
        "Turns a proposal down. The person can still accept it later.",
    ),
    deed(
        "letters.take_back",
        "POST",
        "/papers/{id}/{proposal}/take-back",
        Mine,
        "{ id, proposal: id }",
        "Removes what was added because of a proposal.",
    ),
    // Mail, for which there are also tools of its own
    deed(
        "letters.read_again",
        "POST",
        "/papers/{id}/again",
        Mine,
        "{ id }",
        "Reads a letter again and proposes again what to add, such as when something was wrong the first time.",
    )
    .harmless(),
    deed(
        "letters.delete",
        "DELETE",
        "/papers/{id}",
        Mine,
        "{ id }",
        "Deletes a letter with its files. What was added because of it stays.",
    )
    .undone(),
    deed(
        "mail.mailboxes",
        "GET",
        "/mail/mailboxes",
        Looks,
        "",
        "The person's mailboxes with their folders, and whether the hub still gets in. They add one in the app, under Mail.",
    )
    .shortened(mailboxes),
    deed("mail.drafts", "GET", "/mail/drafts", Looks, "", "Mail that the person has begun to write or that did not go out."),
    deed(
        "mail.look",
        "POST",
        "/mail/look",
        Mine,
        "",
        "Asks the mail services now whether there is something new, without waiting for the next time.",
    )
    .harmless(),
    deed(
        "mail.settings",
        "PUT",
        "/mail/mailboxes/{id}",
        Final,
        "{ id, name: string, signature: string, assistant: boolean /* whether you get to see its mail */, loads_pictures: boolean, syncs_drafts: boolean, follows_up: boolean }",
        "Changes the settings of a mailbox, such as the signature or whether the assistant can see it. Give all of them, \
         as mail.mailboxes shows them.",
    ),
    deed("mail.labels", "GET", "/mail/labels", Looks, "", "The labels with their ids."),
    deed("mail.templates", "GET", "/mail/templates", Looks, "", "The texts that emails can begin with, with their ids."),
    deed(
        "mail.change_label",
        "PUT",
        "/mail/labels/{id}",
        Mine,
        "{ id, name: string, color?: \"#3F7AE0\" }",
        "Renames a label or gives it another color. The mail keeps it. Undo it with the old values.",
    ),
    deed(
        "mail.delete_label",
        "DELETE",
        "/mail/labels/{id}",
        Mine,
        "{ id }",
        "The mail stays, without the label.",
    ).undone(),
    deed(
        "mail.add_template",
        "POST",
        "/mail/templates",
        Mine,
        "{ name: string, subject?: string, text: string }",
        "Saves a text that the person writes often, to begin emails with. Undo it with mail.delete_template.",
    ),
    deed(
        "mail.change_template",
        "PUT",
        "/mail/templates/{id}",
        Mine,
        "{ id, name: string, subject?: string, text: string }",
        "Undo it with the old values.",
    ),
    deed("mail.delete_template", "DELETE", "/mail/templates/{id}", Mine, "{ id }", "").undone(),
    deed("mail.restore_draft", "POST", "/mail/drafts/{id}/restore", Mine, "{ id }", "Brings back a deleted draft."),
    deed(
        "mail.stop_sending",
        "POST",
        "/mail/drafts/{id}/stop",
        Mine,
        "{ id }",
        "Stops an email that is about to be sent or that is scheduled. It is a draft again.",
    ),
    deed(
        "mail.show_pictures",
        "POST",
        "/mail/mails/{id}/pictures",
        Final,
        "{ id: id of one email }",
        "Gets the pictures that an email loads from the internet. The sender can notice that someone has opened it.",
    ),
    deed(
        "mail.remember",
        "POST",
        "/mail/threads/{id}/remember",
        Mine,
        "{ id }",
        "Has the hub read a conversation like a letter, and propose events, reminders and bills because of it. The \
         person finds them above the conversation, under Mail.",
    )
    .harmless(),
    deed("letters.share", "POST", "/papers/{id}/share", Final, "{ id }", "Shows a letter to everyone at home."),
    // Photos and files, for which there are also tools that take many at once
    deed("photos.order", "GET", "/photos/order/spaces", Looks, "", "Whether the hub organizes photos automatically."),
    deed(
        "photos.keep_order",
        "PUT",
        "/photos/order/spaces",
        Shared,
        "{ space: \"home\" | \"private\" | names of the others, on: boolean }",
        "Turns on or off that the hub makes albums, finds the best of nearly equal photos, and sets screenshots and \
         papers apart. What it did stays.",
    ),
    deed(
        "photos.folder_apart",
        "PATCH",
        "/files/{id}",
        Shared,
        "{ id, keep_out_of_photos: boolean }",
        "Keeps what is in a folder out of Photos, such as scans of letters, or shows it there again.",
    ),
    deed("photos.heart", "PUT", "/files/{id}/heart", Shared, "{ id }", "Undo it with photos.no_heart."),
    deed("photos.no_heart", "DELETE", "/files/{id}/heart", Shared, "{ id }", "Removes the person's like."),
    deed(
        "photos.comment",
        "POST",
        "/files/{id}/comments",
        Final,
        "{ id, text: string }",
        "Comments on a photo in the name of the person, for everyone who sees it.",
    ),
    deed(
        "photos.remove_comment",
        "DELETE",
        "/files/{id}/comments/{comment}",
        Shared,
        "{ id, comment: id from photos.details }",
        "Deletes a comment of the person on a photo.",
    )
    .undone(),
    deed(
        "photos.people",
        "GET",
        "/photos/people",
        Looks,
        "",
        "Who is recognized in photos, and in how many. Those of one are in search.",
    ),
    deed(
        "photos.recognize",
        "PUT",
        "/people/{id}/face",
        Final,
        "{ id: id of a person at home }",
        "Recognizes someone in photos from now on. Up to them, or whoever manages their account.",
    ),
    deed(
        "photos.forget_face",
        "DELETE",
        "/people/{id}/face",
        Final,
        "{ id: id of a person at home }",
        "Forgets their face, and does not recognize them any more.",
    ),
    deed("photos.alike", "GET", "/files/{id}/alike", Looks, "{ id }", "Photos that are nearly the same, of which only one is shown."),
    deed(
        "photos.details",
        "GET",
        "/files/{id}/details",
        Looks,
        "{ id }",
        "Hearts and comments on a photo, and what is known about it. Also the earlier versions of any other file.",
    ),
    // The wall and posts
    deed(
        "wall.list",
        "GET",
        "/wall",
        Looks,
        "",
        "The notes on the wall now, which everyone at home reads in passing: where someone is, what is in the oven, what \
         someone has to do. Until is when a note is removed automatically, and why the reason for it.",
    )
    .open()
    .shortened(wall),
    deed(
        "wall.removed",
        "GET",
        "/wall/removed",
        Looks,
        "",
        "The notes that were on the wall in the last 30 days, and who removed them. Nobody if their time was over.",
    )
    .open()
    .shortened(wall),
    deed(
        "wall.write",
        "POST",
        "/wall",
        Shared,
        "{ text: string, photos?: ids of photos, stays?: \"automatically\" | \"until_removed\" | { until: time with offset, \
         such as 2027-03-14T18:30:00+01:00 } }",
        "Puts a note on the wall in the name of the person. Only for people at home, who all see it at once, and never \
         for other homes. Automatically is right unless they said how long. Undo it with wall.remove.",
    )
    .tells(Tells::Home),
    deed(
        "wall.change",
        "PATCH",
        "/wall/{id}",
        Shared,
        "{ id, text?: string, photos?: ids, stays?: as in wall.write }",
        "Changes a note that the person wrote.",
    )
    .tells(Tells::Home),
    deed(
        "wall.remove",
        "DELETE",
        "/wall/{id}",
        Shared,
        "{ id }",
        "Removes any note from the wall, such as when what it asks for is done. Undo it with wall.put_back.",
    ),
    deed(
        "wall.put_back",
        "PUT",
        "/wall/{id}",
        Shared,
        "{ id }",
        "Puts a note back on the wall. With the id of a post of the person, that post becomes a note, and other homes \
         don't see it any more.",
    ),
    deed(
        "files.restore_version",
        "POST",
        "/files/{id}/versions/{version}/restore",
        Shared,
        "{ id, version: id from photos.details }",
        "Gives a file the content that it had before. What it holds now stays in its version history, so the same undoes it.",
    ),
    deed(
        "files.add_to_wiki",
        "POST",
        "/ai/documents/{id}",
        Shared,
        "{ id }",
        "Has a document read from the first page to the last, and puts what people will want to know again into the wiki of \
         those who can see it. New documents about them and what is theirs are read automatically. Takes a few minutes.",
    ),
    deed(
        "files.erase",
        "DELETE",
        "/trash/{id}",
        Final,
        "{ id }",
        "Deletes a file, photo or folder in the trash for good, with everything in it. open shows the trash at files/trash.",
    ),
    deed(
        "posts.list",
        "GET",
        "/posts?count",
        Looks,
        "{ count?: number }",
        "The newest posts of the family and of friends in other homes, with what people said about them. The audience \
         is who sees a post at home, and homes are the other homes that do.",
    )
    .shortened(posts),
    deed(
        "posts.write",
        "POST",
        "/posts",
        Final,
        "{ text: string, audience?: \"home\" | names of the others, photos?: ids of photos, homes?: ids of other homes that \
         see it too, from homes.list }",
        "Writes a post in the name of the person. Everyone at home sees it at once, or the audience if you give one, \
         also photos that were private.",
    ),
    deed(
        "posts.change",
        "PATCH",
        "/posts/{id}",
        Final,
        "{ id, text?: string, audience?: as in posts.write, photos?: ids, homes?: ids }",
        "Changes a post of the person. What you give takes the place of what was there.",
    ),
    deed(
        "posts.remove",
        "DELETE",
        "/posts/{id}",
        Shared,
        "{ id }",
        "Deletes a post, with all that was said about it.",
    )
    .undone(),
    deed("posts.talk", "GET", "/posts/{id}/talk", Looks, "{ id }", "The comments on a post, and who liked it."),
    deed(
        "posts.comment",
        "POST",
        "/posts/{id}/comments",
        Final,
        "{ id, text: string }",
        "Comments on a post in the name of the person, for everyone who sees it.",
    ),
    deed(
        "posts.remove_comment",
        "DELETE",
        "/posts/{id}/comments/{comment}",
        Shared,
        "{ id, comment: id from posts.talk }",
        "Deletes a comment of the person.",
    )
    .undone(),
    deed("posts.heart", "PUT", "/posts/{id}/heart", Shared, "{ id }", "The person likes a post. Undo it with posts.no_heart."),
    deed("posts.no_heart", "DELETE", "/posts/{id}/heart", Shared, "{ id }", "Undo it with posts.heart."),
    deed(
        "photos.clear_copies",
        "DELETE",
        "/photos/order/{id}/copies",
        Shared,
        "{ id }",
        "Moves the copies that the hub found into the trash. The id is the one of what the hub did, from the place photos/organized.",
    ),
    deed(
        "photos.edit",
        "PUT",
        "/files/{id}/edit",
        Shared,
        "{ id, turns: 0 to 3 quarters clockwise, tilt: -45 to 45 degrees, crop: { x, y, width, height } }",
        "Turns, straightens and crops a photo, with crop in shares of 1 after turning. The original is kept: turns 0, \
         tilt 0 and the whole crop restore it.",
    ),
    deed(
        "home.never",
        "PUT",
        "/photos/home/never/{id}",
        Mine,
        "{ id }",
        "Never shows a photo on Home again. Undo it with home.show_again.",
    ),
    deed("home.show_again", "DELETE", "/photos/home/never/{id}", Mine, "{ id }", "Shows a photo on Home again."),
    deed(
        "home.photo",
        "PUT",
        "/photos/home",
        Mine,
        "{ photo: id | null }",
        "Keeps one photo in the person's photo widget. With null the hub chooses another one of the best every day, as \
         usual. For the picture behind everything on Home, use background.choose.",
    ),
    deed(
        "background.get",
        "GET",
        "/background",
        Looks,
        "",
        "The person's background: what is behind the start window on a PC, which opens with the app and has all their \
         apps, behind Home on other computers and on a tablet on the wall, and what they see when they sign in.",
    ),
    deed(
        "background.choose",
        "PUT",
        "/background",
        Mine,
        "{ kind: \"photo_of_the_day\" } | { kind: \"photo\", id: id of a photo } | { kind: \"scene\", id: \"earth\" | \
         \"snowy-church\" | \"northern-lights\" | \"winter-forest\" | \"lofoten\" | \"udaipur\" | \"cherry-blossoms\" | \
         \"beech-forest\" | \"moon\" | \"mars\" }",
        "Chooses the person's background on all their devices. Something moves in every scene, such as falling snow. The \
         photo of the day is one of the best photos that everyone at home can see, and another one every day. Anyone in \
         the room can see it, so ask before you use a private photo. home.wish with the thing `background` hides it \
         everywhere but at the sign-in, which is None in Settings > Background.",
    ),
    deed(
        "home.page",
        "GET",
        "/home/page?time_zone",
        Looks,
        "",
        "What is on the person's Home page now, the most important first, with why it is there, and in `others` what else \
         could be there. A PC shows Home only as a full screen, for a tablet on the wall, and otherwise has widgets on \
         its desktop, which people choose themselves. You choose it for them ahead of time, where each thing stands and how large it is too. What they \
         always or never want to see is in `wish`. Anyone in the room can see it, so there is nothing private on it.",
    ),
    deed(
        "home.wish",
        "PUT",
        "/home/page/wish",
        Mine,
        "{ thing: { kind: string, id?: string } /* from home.page */, show?: boolean }",
        "Whether one thing is on the person's Home, in the place of what they wanted of it before: always when there is \
         something to show with show true, never with false, and chosen automatically if you leave it out. The answer is \
         what they wanted before, which undoes it.",
    ),
    deed(
        "home.automatic",
        "PUT",
        "/home/page/automatic?time_zone",
        Mine,
        "{ automatic: boolean }",
        "Whether the person's Home page follows what is going on. With false it stays as it is now, except for what is \
         urgent. Undo it with the other one.",
    ),
    // The home
    deed(
        "weather",
        "GET",
        "/weather?latitude&longitude",
        Looks,
        "{ latitude?: number, longitude?: number }",
        "The weather in the coming hours and days, at home if you give no place. In °C, mm and m/s. null if \
         the weather is turned off. Where they are known, `more` has official warnings, `soon` with the rain of the \
         next minutes in mm/h every 5 minutes, `weeks` with days further ahead, `lights` with northern or southern \
         lights from 0 to 1, `air` with the air quality index from 1 (good) to 5, and `sea`.",
    )
    .open()
    .shortened(weather),
    deed(
        "places.list",
        "GET",
        "/places",
        Looks,
        "",
        "Places with a name, such as Grandma's, that the map and shared locations know.",
    )
    .says_who(),
    deed(
        "places.add",
        "POST",
        "/places",
        Shared,
        "{ audience: \"private\" | \"home\" | names of the others, name: \"School\", address?: string, latitude: number, longitude: number, icon?: one emoji }",
        "Gives a place a name. places.find knows where an address is. Undo it with places.remove.",
    )
    .says_who()
    .adds(),
    deed(
        "places.change",
        "PUT",
        "/places/{id}",
        Shared,
        "{ id, name: string, icon?: one emoji }",
        "Give both, as places.list shows them. Undo it with the old values.",
    ),
    deed("places.remove", "DELETE", "/places/{id}", Shared, "{ id }", "").undone(),
    deed(
        "places.show",
        "PUT",
        "/places/{id}/shown",
        Mine,
        "{ id, clock: boolean, weather: boolean }",
        "Whether the person sees a saved place in the world clock of their calendar (up to 4) and in the Weather app. Give \
         both, as shown_in of places.list has them. Undo it with the old values.",
    ),
    deed(
        "places.show_town",
        "POST",
        "/places/shown",
        Mine,
        "{ place: { address: \"Jaipur, Rajasthan, India\", latitude: number, longitude: number, country?: \"IN\" }, \
         shown_in: { clock?: boolean, weather?: boolean } }",
        "The same for a place that isn't saved yet. It saves it, only for this person. places.find knows where it is. Undo it \
         with places.remove if is_new, and otherwise with places.show.",
    ),
    deed(
        "weather.allow",
        "PUT",
        "/home/weather",
        Final,
        "{ allowed: boolean }",
        "Whether the hub asks a weather service for the weather at home, which tells it roughly where that is. Only for \
         administrators.",
    ),
    deed("places.home", "GET", "/home/location", Looks, "", "Where the home is.").open(),
    deed(
        "places.find",
        "GET",
        "/locations?search",
        Shared,
        "{ search: string }",
        "Finds an address with a map service on the internet, which gets to see what you search for.",
    )
    .open(),
    deed(
        "places.move_home",
        "PUT",
        "/home/location",
        Shared,
        "{ address: string, latitude: number, longitude: number, country?: \"NO\" }",
        "Where the home is, for the weather, holidays and maps. Only for administrators. Undo it with the old place.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "photo_sources.list",
        "GET",
        "/sources",
        Looks,
        "",
        "Other systems the hub brings photos over from, such as Immich, and how far it is.",
    ),
    deed("photo_sources.look", "POST", "/sources/{id}/look", Mine, "{ id }", "Asks one of them now what is new."),
    // The house. use_devices switches things, and look_at_plugins knows the plugins
    deed(
        "photo_sources.change",
        "POST",
        "/sources/{id}",
        Mine,
        "{ id, stay_connected?: boolean, paused?: boolean }",
        "Whether new photos come over from one of them automatically. Undo it with the old values.",
    ),
    deed(
        "photo_sources.remove",
        "DELETE",
        "/sources/{id}",
        Final,
        "{ id }",
        "Disconnects one. The photos that came over stay. Connecting it again takes its key.",
    ),
    deed(
        "house.change",
        "PATCH",
        "/house/{id}",
        Shared,
        "{ id, name?: string, room?: string, room_id?: id, only_this_part?: boolean, hidden?: boolean }",
        "Calls a device something else for everyone, puts it in another room, or hides it. An empty name restores the \
         original one, and an empty room takes it out of its room. A room that doesn't exist yet is added. Give room_id \
         from rooms.list if several have the same name. The other parts of the same device move along unless \
         only_this_part is true.",
    )
    .tells(Tells::Home),
    deed(
        "house.add_appliance",
        "POST",
        "/house/appliances",
        Shared,
        "{ name: string, kind: \"light\" | \"fan\" | \"switch\", what?: string, parts: id[], room?: id from rooms.list }",
        "Adds a lamp, heater or anything else that isn't smart itself and says which devices control it: its smart plug, a \
         relay, or all smart bulbs in it. It becomes a device of its own with its own name, room and history, and its parts \
         are no longer listed on their own. Automations for all lights include a lamp on a plug then. kind is switch for \
         everything that is no lamp or fan, and what says more exactly what it is, such as ceiling_lamp, pendant_lamp, \
         floor_lamp, table_lamp, wall_lamp, string_lights, christmas_tree, heater, coffee_maker, humidifier, tv, computer \
         or washing_machine. Without a room, it is where its first \
         part is. Offer this when you notice that a plug is called like a lamp, or when several bulbs are in one lamp.",
    ).undone()
    .tells(Tells::Home)
    .open(),
    deed(
        "house.change_appliance",
        "PATCH",
        "/house/appliances/{id}",
        Shared,
        "{ id, kind?: \"light\" | \"fan\" | \"switch\", what?: string | null, parts?: id[] /* all of them */ }",
        "Says what one of the house_appliances is, or which devices control it now, such as after someone put in another \
         bulb or plug. Its name, room, history and automations stay. Use house.change for its name and room.",
    ).undone()
    .tells(Tells::Home)
    .open(),
    deed(
        "house.remove_appliance",
        "DELETE",
        "/house/appliances/{id}",
        Shared,
        "{ id }",
        "Removes one of the house_appliances. The devices that control it stay, and are listed on their own again.",
    ).undone()
    .open(),
    deed(
        "rooms.list",
        "GET",
        "/house/rooms",
        Looks,
        "",
        "The floors of the home from the lowest to the highest, and all rooms with the floor that they are on.",
    )
    .open(),
    deed(
        "rooms.add",
        "POST",
        "/house/rooms",
        Shared,
        "{ name: string, floor?: id }",
        "Adds a room, on a floor from rooms.list if you know it.",
    ).undone()
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.change",
        "PATCH",
        "/house/rooms/{id}",
        Shared,
        "{ id, name?: string, floor?: id | null, at?: number /* how many rooms on its floor are before it */ }",
        "Renames a room, or says on which floor it is and where in the list.",
    ).undone()
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.remove",
        "DELETE",
        "/house/rooms/{id}",
        Shared,
        "{ id }",
        "Removes a room. Its devices stay, and are in no room then.",
    ).undone()
    .open(),
    deed(
        "rooms.add_floor",
        "POST",
        "/house/floors",
        Shared,
        "{ name: string, at?: number /* how many floors are below it, all of them if you leave it out */ }",
        "Adds a floor, such as “Upstairs” or “Basement”.",
    ).undone()
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.change_floor",
        "PATCH",
        "/house/floors/{id}",
        Shared,
        "{ id, name?: string, at?: number /* how many floors are below it */ }",
        "Renames a floor or moves it up or down.",
    ).undone()
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.remove_floor",
        "DELETE",
        "/house/floors/{id}",
        Shared,
        "{ id }",
        "Removes a floor. Its rooms stay, and are on no floor then.",
    ).undone()
    .open(),
    deed(
        "rooms.heating",
        "GET",
        "/house/heating",
        Looks,
        "",
        "What keeps the temperature of each room that has something for it. Without a setup, its automation does more, and you \
         change that one with save_automation.",
    )
    .open(),
    deed(
        "rooms.heat",
        "PUT",
        "/house/rooms/{id}/heating",
        Shared,
        "{ id: id of the room, sensors: id[], heaters: id[] /* the best first, the others only help */, coolers?: id[] /* \
         what cools it in the same way */, target?: number /* in °C, to begin with */, \
         save_when_expensive?: number /* so many °C less while electricity is expensive, up to 3 */ }",
        "Has the hub keep one temperature in a room, with everything that heats it: heaters on a plug, thermostats, a heat \
         pump. With coolers, people choose the mode heat or cool at its thermostat, and it never does both. It makes an \
         automation and a thermostat in that room, and use_devices sets the temperature there. Use this instead of an \
         automation of your own, unless it has to do more. To end it, delete the automation.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.scenes",
        "GET",
        "/house/scenes",
        Looks,
        "",
        "The scenes that people have made here, with the id of their automation. Without a setup, the automation does more, \
         and you change that one with save_automation.",
    )
    .open(),
    deed(
        "rooms.add_scene",
        "POST",
        "/house/scenes",
        Shared,
        "{ name, room?: id, devices: { device: id, to: { do: string, to?: any }[] /* such as [{ do: \"level\", to: 20 }] */ \
         }[] }",
        "Makes a button that sets several devices at once, such as \"Movie night\". People see and change it in Smart home, \
         and automations can start it. Use this instead of an automation of your own, unless it has to do more.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.change_scene",
        "PUT",
        "/house/scenes/{id}",
        Shared,
        "{ id: id of its automation, name, room?, devices /* all of them, as in add_scene */ }",
        "Changes a scene. To remove one, delete the automation.",
    )
    .tells(Tells::Home)
    .open(),
    deed("rooms.schedules", "GET", "/house/schedules", Looks, "", "The weekly schedules of devices, like rooms.scenes.")
        .open(),
    deed(
        "rooms.add_schedule",
        "POST",
        "/house/schedules",
        Shared,
        "{ device: id, changes: { at: \"06:30\", days?: string[] /* such as Monday, every day without */, to: { device: id, \
         to: { do: string, to?: any }[] }[] }[] }",
        "Sets a device and its settings at the same times every week, like the timer of a heat pump. People see and change it \
         on the page of the device.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "rooms.change_schedule",
        "PUT",
        "/house/schedules/{id}",
        Shared,
        "{ id: id of its automation, device, changes /* all of them, none to remove it */ }",
        "Changes a weekly schedule.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "electricity.prices",
        "GET",
        "/electricity?from&until",
        Looks,
        "{ from?: time, until?: time }",
        "What the home pays for electricity, and what a kilowatt-hour costs at each time with the grid fee and all taxes, from \
         two days ago on and as far as the prices are known. Those of tomorrow come in the afternoon. `hours` has when each \
         hour begins, and its price. In automations, it's `electricity`.",
    )
    .shortened(electricity)
    .open(),
    deed(
        "electricity.use",
        "GET",
        "/electricity/use?from&until&columns",
        Looks,
        "{ from?: time, until?: time, columns?: number /* parts of the same length, such as 24 for the hours of a day */ }",
        "How much electricity each device used in kWh, and what that cost, those that used most first, in the last 24 hours \
         without times. null where nobody knows. `home` is what the whole home used, if there is a meter for that.",
    )
    .open(),
    deed(
        "electricity.meter",
        "PUT",
        "/electricity/meter",
        Shared,
        "{ device: id or null }",
        "Says which device measures what the whole home uses, such as a reader on the electricity meter, so that it doesn't \
         count twice. Only for administrators.",
    )
    .open(),
    deed("electricity.choices", "GET", "/electricity/choices", Looks, "", "The contracts that are usual where the home is, and the areas with market prices.").open(),
    deed(
        "electricity.set",
        "PUT",
        "/electricity",
        Shared,
        "{ contract: as electricity.prices and electricity.choices show it, also_before?: boolean /* the one before was \
         wrong */ }",
        "What the home pays for a kilowatt-hour, in its money and with taxes: a fixed price or the market price, what the \
         supplier adds, the grid fee also by time of day, and the support of the state. Ask for their bill instead of guessing. \
         Only for administrators. Undo it with the old one.",
    )
    .open(),
    deed(
        "electricity.remove",
        "DELETE",
        "/electricity",
        Shared,
        "",
        "Removes what the home pays, so that nothing has a price any more. Only for administrators. Undo it with \
         electricity.set and what electricity.prices showed before.",
    )
    .open(),
    deed(
        "house.set_up_old",
        "POST",
        "/house/automations/old/{id}/set-up",
        Shared,
        "{ id: id from open_automations }",
        "Has the hub write an automation from Home Assistant that waits anew, if open_automations says that it has \
         understood all of it. It's for everyone at home and turned on if it was. Answers with the automation, which you can \
         change with save_automation. To end it, delete the automation, and the old one waits again.",
    )
    .tells(Tells::Home)
    .open(),
    deed(
        "house.dismiss_old",
        "DELETE",
        "/house/automations/old/{id}",
        Shared,
        "{ id: id from open_automations }",
        "Takes an automation from Home Assistant that waits off the list, when people don't want it here. One that you have \
         written anew goes by itself, see `replaces` of save_automation.",
    ).undone()
    .open(),
    deed(
        "house.set_own",
        "POST",
        "/house/automations/{id}/devices/{device}/do",
        Mine,
        "{ id: id of the automation, device: id from open_automations, do: \"on\" | \"off\" | \"target\" | \"mode\", to?: number | string }",
        "Changes a setting or a virtual device of an automation that isn't for everyone at home. Everything else is for \
         use_devices. Undo it with the old value.",
    ),
    deed(
        "house.add",
        "POST",
        "/house/adding",
        Shared,
        "{ code: string /* starts with MT:, or the 11 digits */ }",
        "Adds a new Matter device to the home with the code that is printed on it. It has to have power and be close by. \
         house.adding says how far it is. A phone or a computer with Bluetooth helps when someone adds it in the app, in \
         Smart home with the plus sign, so suggest that if it isn't found. The password of the Wi-Fi belongs there, too.",
    )
    .open(),
    deed(
        "house.adding",
        "GET",
        "/house/adding",
        Looks,
        "",
        "How far the device is that is being added now, or why the last one couldn't be added.",
    )
    .open(),
    deed(
        "house.nearby",
        "GET",
        "/house/nearby",
        Looks,
        "{ looks?: boolean /* asks all of them now, so look again a few seconds later */ }",
        "The TVs and speakers in the network at home that aren't in the smart home yet.",
    )
    .open(),
    deed(
        "house.add_nearby",
        "POST",
        "/house/nearby",
        Shared,
        "{ id: id from house.nearby }",
        "Adds one of them. If it `asks`, someone has to allow it on its screen right after that, so check first that they \
         are there.",
    )
    .open(),
    deed(
        "house.change_nearby",
        "PATCH",
        "/house/nearby",
        Shared,
        "{ id, dismissed: boolean /* true = the Smart home page doesn't suggest it */ }",
        "Nothing else changes.",
    )
    .open(),
    deed(
        "house.play",
        "POST",
        "/house/{id}/playing",
        Shared,
        "{ id: id of the device, files: string[] /* ids of photos, videos or music, in their order */, seconds?: number \
         /* for each photo */ }",
        "Shows photos and videos of the hub on a TV, one after the other, or plays music on a speaker. It turns a TV on. \
         What a device can play is in its `plays`. Everyone in the room sees it, so only use what the person asked for.",
    )
    .open(),
    deed("house.playing", "GET", "/house/playing", Looks, "", "What devices play from the hub right now.").open(),
    deed(
        "house.change_playing",
        "PATCH",
        "/house/{id}/playing",
        Mine,
        "{ id: id of the device, at?: number /* from 0 */, seconds?: number, is_paused?: boolean }",
        "Goes to another photo or video, or stays at this one.",
    )
    .open(),
    deed(
        "house.stop_playing",
        "DELETE",
        "/house/{id}/playing",
        Mine,
        "{ id: id of the device }",
        "Ends what a device plays from the hub. The TV stays on.",
    )
    .open(),
    deed("house.stop_adding", "DELETE", "/house/adding", Mine, "", "Stops adding a device.").open(),
    deed(
        "house.remove",
        "DELETE",
        "/house/{id}",
        Final,
        "{ id }",
        "Removes a device from the home, with its settings. To add it again, someone needs its code.",
    )
    .open(),
    deed(
        "house.share",
        "POST",
        "/house/{id}/invite",
        Final,
        "{ id }",
        "Gives you a code with which another app, such as Apple Home, can use a device as well. It is valid for \
         15 minutes. Whoever has the code can control the device from then on.",
    )
    .open(),
    deed(
        "house.other_apps",
        "GET",
        "/house/other-apps",
        Looks,
        "",
        "The other apps that use what is in the hub, such as Apple Home, Google Home and Alexa, and the `devices` that they \
         see. For them the hub is a Matter bridge.",
    )
    .open(),
    deed(
        "house.change_other_apps",
        "PATCH",
        "/house/other-apps",
        Final,
        "{ is_on?: boolean, invite?: boolean, remove?: number, show?: id[], hide?: id[] }",
        "Turns that on or off, and says which devices other apps see. `invite` gives you a code for 15 minutes with which \
         another app can add the hub, and `remove` takes an app's access away. Whoever can use the app controls the devices \
         from then on, so locks and garage doors are only there when someone asks for them.",
    )
    .open(),
    deed(
        "house.look_for_updates",
        "POST",
        "/house/updates",
        Mine,
        "",
        "Asks the makers of the devices for new firmware now. What there is stands in the details of each device.",
    )
    .harmless()
    .open(),
    deed(
        "house.update",
        "POST",
        "/house/{id}/update",
        Final,
        "{ id }",
        "Installs the new firmware of a device. That takes up to an hour, and the old one can't be installed again.",
    )
    .open(),
    deed("house.stop_update", "DELETE", "/house/{id}/update", Mine, "{ id }", "Stops it before it is installed.").open(),
    deed(
        "plugins.pause",
        "POST",
        "/plugins/{id}",
        Shared,
        "{ id, paused: boolean }",
        "Stops a plugin for a while, or lets it go on. Only for administrators.",
    ),
    deed(
        "plugins.remove",
        "DELETE",
        "/plugins/{id}",
        Final,
        "{ id }",
        "Takes a plugin out, with its devices and everything it wrote. Only for administrators.",
    ),
    deed(
        "connectors.list",
        "GET",
        "/connectors",
        Looks,
        "",
        "The connectors of the person: servers elsewhere such as GitHub's that you can use, what each can do, what you may \
         do there and what is wrong with it. Only people add and change them, in Settings › Connections.",
    ),
    deed(
        "connectors.refresh",
        "POST",
        "/connectors/{id}/refresh",
        Mine,
        "{ id }",
        "Connects to one again and asks it what it can do.",
    ),
    // Safety
    deed(
        "backups.list",
        "GET",
        "/backups",
        Looks,
        "",
        "Where copies of the hub are, when the last one was made and whether something is wrong. Only for administrators.",
    ),
    deed("backups.run", "POST", "/backups/run", Mine, "", "Makes copies now, without waiting for the next time. Only for administrators.")
        .harmless(),
    deed(
        "backups.remove",
        "DELETE",
        "/backups/{id}",
        Final,
        "{ id }",
        "Stops making copies there. What is there already stays. Only for administrators.",
    ),
    deed(
        "restore_points.list",
        "GET",
        "/restore-points",
        Looks,
        "",
        "Earlier states of everything the family shares that one can go back to. Going back is up to administrators, \
         in the app.",
    ),
    deed(
        "restore_points.add",
        "POST",
        "/restore-points",
        Mine,
        "{ label: string }",
        "Keeps the state of this moment, before something risky. Only for administrators.",
    ),
    deed(
        "restore_points.restore",
        "POST",
        "/restore-points/{id}/restore",
        Final,
        "{ id }",
        "Puts everything the family shares back to how it was then. The hub keeps the state of now as a restore point \
         first. Only for administrators. For a single change, take changes.undo.",
    ),
    deed(
        "restore_points.remove",
        "DELETE",
        "/restore-points/{id}",
        Final,
        "{ id }",
        "Deletes a restore point. Only for administrators.",
    ),
    deed(
        "restore_points.private",
        "GET",
        "/ai/restore-points",
        Looks,
        "",
        "Earlier states of what only this person sees.",
    ),
    deed(
        "restore_points.restore_private",
        "POST",
        "/ai/restore-points/{id}/restore",
        Final,
        "{ id: id from restore_points.private }",
        "Puts everything that only this person sees back to how it was then. The hub keeps the state of now first.",
    ),
    deed("hub.rename", "PUT", "/hub/name", Shared, "{ name: string }", "What the home is called, here and in connected homes. Only for administrators.")
        .tells(Tells::Home)
        .open(),
    deed("hub.updates", "GET", "/hub/updates", Looks, "", "Which version the hub has, and whether there is a newer one.").open(),
    deed(
        "hub.computer",
        "GET",
        "/hub/computer",
        Looks,
        "",
        "The computer that the hub runs on: what it is, how long it has been on, and how busy, full and warm it is, now \
         and during the last 24 hours. Look here when the hub is slow. Only for administrators.",
    ),
    deed(
        "hub.logs",
        "GET",
        "/hub/computer/logs?part&problems&with&before&most",
        Looks,
        "{ part?: \"hub\" | \"smart-home\" | \"keeper\" /* keeper: startup and updates */, problems?: boolean /* only \
         warnings and errors */, with?: string /* only lines with this */, before?: string /* the time of a line, for \
         older ones */, most?: number /* begin with 100 */ }",
        "What the programs of the hub have written down in the last 14 days, the newest lines. Look here when something \
         of the hub or the smart home doesn't work and nothing else says why. Only for administrators.",
    ),
    deed("hub.look_for_updates", "POST", "/hub/updates/look", Mine, "", "Looks now whether there is a newer version. Only for administrators.")
        .harmless(),
    deed(
        "hub.update",
        "POST",
        "/hub/updates/install",
        Final,
        "",
        "Installs the newer version. The hub is gone for a moment, and what you are doing here goes on afterwards. Only \
         for administrators.",
    ),
    deed(
        "hub.automatic_updates",
        "PUT",
        "/hub/updates/automatic",
        Final,
        "{ on: boolean }",
        "Whether the hub installs new versions automatically. Only for administrators.",
    ),
    deed(
        "hub.from_anywhere",
        "GET",
        "/hub/away",
        Looks,
        "",
        "Whether apps reach the hub when they are not at home (Remote access), and whether people can sign in with a browser (Browser access).",
    ),
    deed(
        "hub.switch_from_anywhere",
        "PUT",
        "/hub/away",
        Final,
        "{ on?: boolean /* Remote access */, browsers?: boolean /* Browser access */ }",
        "Remote access: whether the apps of the family reach the hub from anywhere, or only at home. Browser access: \
         whether people can also sign in with a browser. Only for administrators.",
    )
    .onto("/hub/away"),
    deed(
        "hub.web_address",
        "GET",
        "/hub/web-address",
        Looks,
        "",
        "The web address of the home, for links to albums, files and meetings, for signing in with a browser and for \
         connected apps, and whether it works. Administrators set it up in Settings > Your home. Only for administrators.",
    ),
    deed(
        "hub.start_with_computer",
        "PUT",
        "/hub/start-by-itself",
        Final,
        "{ on: boolean }",
        "Whether the hub starts with the computer that it runs on. Only for administrators.",
    ),
    deed("hub.search_models", "GET", "/search/models", Looks, "", "Which models make search work. Another one is up to administrators, in the app."),
    deed(
        "devices.list",
        "GET",
        "/devices",
        Looks,
        "",
        "Where the person is signed in, such as to find a lost phone. ",
    ),
    deed(
        "devices.rename",
        "PUT",
        "/devices/{id}/name",
        Mine,
        "{ id, name: string }",
        "Gives one of the person's devices another name, also a computer that you work on. Undo it with the old name.",
    ),
    deed(
        "devices.sign_out",
        "DELETE",
        "/devices/{id}",
        Final,
        "{ id }",
        "Signs the person out on one of their devices, such as a phone that is lost.",
    ),
    deed(
        "devices.computers",
        "GET",
        "/ai/computers",
        Looks,
        "",
        "Computers that you can work on: whether each is on, who else can use it (open_to), what it is used for now, and who shares it with the person (lent_by).",
    )
    .shortened(computers),
    deed(
        "devices.share_computer",
        "PUT",
        "/ai/computers/{id}/open-to",
        Final,
        "{ id: one of the person's own computers, audience: \"home\" | \"private\" | names of the others }",
        "Who else at home can use a computer with their assistant. Each of them gets a separate space there and can't get to anyone else's files. With \"private\", nobody else can, and what they run there stops.",
    )
    .says("Can be used by"),
    deed(
        "accounts.list",
        "GET",
        "/accounts",
        Looks,
        "",
        "Accounts of other services that the person has connected, such as Google, and what the hub uses each for.",
    ),
    deed(
        "accounts.turn_off",
        "DELETE",
        "/accounts/{id}/parts/{part:word}",
        Final,
        "{ id, part: \"mail\" | \"calendars\" | \"models\" }",
        "The hub does not use an account for this any more, and what came from there goes away here. The service keeps it.",
    ),
    deed(
        "accounts.remove",
        "DELETE",
        "/accounts/{id}",
        Final,
        "{ id }",
        "Disconnects an account. What came from there goes away here, and the service keeps it. Connecting it again takes \
         a new sign-in by the person.",
    ),
    deed(
        "apps.list",
        "GET",
        "/apps",
        Looks,
        "",
        "Apps that other people made and that the person connected to the hub.",
    ),
    deed(
        "apps.change",
        "PUT",
        "/apps/{id}",
        Final,
        "{ id, areas: { [area from apps.list]: \"read\" | \"write\" }, private: boolean /* also what only this person sees */ }",
        "What an app can do in the hub. What is left out is closed to it.",
    ),
    deed(
        "apps.disconnect",
        "DELETE",
        "/apps/{id}",
        Final,
        "{ id }",
        "Disconnects an app, so that it cannot use the hub any more.",
    ),
    deed(
        "homes.list",
        "GET",
        "/homes",
        Looks,
        "",
        "Homes of friends that are connected with this one, who can be found there, and what this home shares with each. `decides_for` are the people here for whom the person can use homes.let_find.",
    ),
    deed(
        "homes.invite",
        "POST",
        "/homes/invitations",
        Final,
        "{ find: string[] /* people of this home who can be found from there */ }",
        "Makes an invitation for another home. The person sends the link to the friends. It works once, for a week. Only for administrators.",
    ),
    deed(
        "homes.connect",
        "POST",
        "/homes",
        Final,
        "{ link: string, find: string[] /* people of this home who can be found from there */ }",
        "Accepts the invitation of another home. Only for administrators.",
    ),
    deed(
        "homes.let_find",
        "PUT",
        "/homes/{home}/found",
        Final,
        "{ home: string, person: string, on: boolean }",
        "Lets someone of this home be found from another one, with name and picture, or not any more.",
    ),
    deed(
        "share.at_home",
        "PUT",
        "/shares/{area:word}/{item}/audience",
        Shared,
        "{ area: \"calendars\" | \"photos\" | \"files\" | \"screens\" | \"contacts\" | \"things\" | \"wiki\" | \"automations\", item: string /* the id of a calendar, an album, a folder or file, a screen, a contact, of anything else in entities, such as a list, of a page or a memo of the wiki, or of an automation */, audience: \"home\" | \"private\" | names of the others }",
        "Shows something to these people at home and to nobody else, with everything in it. A screen takes along the tables that were made for it, and a thing what belongs to it in other tables. A page keeps its sources that the others can't see to itself. So never copy or make it again for that. Undo it by showing it to those who saw it before.",
    )
    .so_far("/shares/{area:word}/{item}"),
    deed(
        "share.who_can_see",
        "POST",
        "/access",
        Looks,
        "{ source: \"files\" | \"mail\" | \"posts\" | \"wiki\" | \"memos\" | \"conversations\" | \"home\" /* \"home\" for events, contacts, lists, automations and everything else in entities */, id: string }",
        "Who can see one thing at home and in other homes, whether the assistant and connected apps can read it, where it is kept and who added it. For whoever asks who can see something, instead of a guess.",
    ),
    deed(
        "homes.shared_with",
        "GET",
        "/shares/{area:word}/{item}",
        Looks,
        "{ area: \"calendars\" | \"photos\" | \"files\" | \"screens\", item: string /* the id of a calendar, an album, a folder or file, or a screen */ }",
        "Which homes see something, what they can be allowed to do with it (`ways`), and whether anyone can open it with a link.",
    ),
    deed(
        "homes.share",
        "PUT",
        "/shares/{area:word}/{item}/homes/{home}",
        Final,
        "{ area: \"calendars\" | \"photos\" | \"files\" | \"screens\", item: string /* the id of a calendar, an album, a folder or file, or a screen */, home: string, access: \"busy\" | \"read\" | \"edit\" }",
        "Lets another home see something, with everything that is added later, or changes what it may do. \"busy\" is for calendars and says only when there is something. \"edit\" lets everyone there change it too. Where photos were taken is never shared. A screen is shared with what it shows, but without events, photos, files and devices on it. homes.list knows the homes.",
    ),
    deed(
        "share.create_link",
        "PUT",
        "/shares/{area:word}/{item}/link",
        Final,
        "{ area: \"photos\" | \"files\", item: string /* the id of an album, a folder or a file */, until: string | null /* such as 2026-08-01T00:00:00Z */ }",
        "Makes a link that opens an album, a folder or a file in any browser, for people without an account. Everyone who gets the link can view and download all of it, also what is added later, but not where photos were taken. Says what the link is. If there is one already, it is that one, and only until when it works can be different. Give it to whoever asked for it as it is. homes.shared_with says whether there is a link.",
    ),
    deed(
        "share.turn_off_link",
        "DELETE",
        "/shares/{area:word}/{item}/link",
        Shared,
        "{ area: \"photos\" | \"files\", item: string }",
        "The link to something doesn't work any more. A new one is another link.",
    ),
    deed(
        "homes.stop_sharing",
        "DELETE",
        "/homes/{home}/shares/{share}",
        Shared,
        "{ home: string, share: string }",
        "Stops sharing something with another home.",
    ),
    deed("homes.take_back", "DELETE", "/homes/invitations/{id}", Mine, "{ id }", "An invitation for another home that nobody has used yet does not work any more. Only for administrators."),
    deed(
        "homes.hide_received",
        "DELETE",
        "/homes/received/{id}",
        Shared,
        "{ id: id of something that another home shares }",
        "Takes it off the pages here. The other home does not hear of it. Undo it with homes.show_received.",
    ),
    deed("homes.show_received", "PUT", "/homes/received/{id}", Shared, "{ id }", "Undo it with homes.hide_received."),
    deed(
        "homes.end",
        "DELETE",
        "/homes/{home}",
        Final,
        "{ home: string }",
        "Ends the connection with another home. Everything shared with it is unshared. Only for administrators.",
    ),
];

pub fn find(name: &str) -> Option<&'static Deed> {
    DEEDS.iter().find(|deed| deed.name == name.trim())
}

impl Deed {
    /// The tool that it belongs to.
    pub fn part(&self) -> &'static Part {
        PARTS.iter().find(|part| part.has(self)).expect("a test makes sure that every deed has a part")
    }

    /// Whether it changes nothing. It can still ask a service on the internet for something.
    pub fn only_gets(&self) -> bool {
        self.effect == Effect::Looks || self.method == "GET"
    }

    /// The request that does it. An error says what is missing, for the AI.
    pub fn request(&self, mut input: Map<String, Value>, time_zone: &str) -> Result<HubRequest, String> {
        let (path, asked) = self.path.split_once('?').unwrap_or((self.path, ""));
        let mut whole = String::new();
        for part in path.split('/').skip(1) {
            whole.push('/');
            match part.strip_prefix('{').and_then(|part| part.strip_suffix('}')) {
                Some(part) if part.ends_with(":word") => {
                    let name = part.trim_end_matches(":word");
                    let is_word = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase());
                    match input.remove(name) {
                        Some(Value::String(word)) if is_word(&word) => whole.push_str(&word),
                        _ => return Err(format!("{} needs {name}, which is a word", self.name)),
                    }
                }
                Some(name) => {
                    let given = input.remove(name).and_then(|given| given.as_str()?.trim().parse::<Uuid>().ok());
                    whole.push_str(
                        &given
                            .ok_or_else(|| format!("{} needs {name}, which is an id and not a name", self.name))?
                            .to_string(),
                    );
                }
                None => whole.push_str(part),
            }
        }
        let mut query = Vec::new();
        for name in asked.split('&').filter(|name| !name.is_empty()) {
            if name.contains('=') {
                query.push(name.to_owned());
                continue;
            }
            let given = if name == "time_zone" { Some(json!(time_zone)) } else { input.remove(name) };
            let given = given.and_then(|given| match given {
                Value::Null => None,
                Value::String(text) => Some(text),
                other => Some(other.to_string()),
            });
            query.extend(given.map(|given| format!("{name}={}", in_an_address(&given))));
        }
        if !query.is_empty() {
            whole += &format!("?{}", query.join("&"));
        }
        let body = match self.takes(BODY).then(|| input.remove(BODY)).flatten() {
            Some(body) => Some(body),
            None if self.method == "GET" || self.input.is_empty() => None,
            None => Some(Value::Object(input)),
        };
        Ok(HubRequest { method: self.method, path: whole, body })
    }
}

pub fn in_an_address(text: &str) -> String {
    let is_plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._~".contains(byte);
    let bytes =
        text.bytes().map(|byte| if is_plain(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") });
    bytes.collect()
}

/// Which folders there are is worth knowing, their ids are not.
fn mailboxes(mut all: Value) -> Value {
    for mailbox in all.as_array_mut().into_iter().flatten() {
        let folders =
            mailbox["folders"].as_array().into_iter().flatten().map(|folder| folder["name"].clone()).collect();
        mailbox["folders"] = Value::Array(folders);
        mailbox["service"] = mailbox["service"]["name"].clone();
    }
    all
}

/// Without the words by which the app recognizes what belongs on a list.
fn lists(mut all: Value) -> Value {
    for list in all.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        list.retain(|name, _| !["words", "tasks", "page"].contains(&name.as_str()));
    }
    all
}

/// What each has installed is in the instructions for working there.
fn computers(mut all: Value) -> Value {
    for computer in all.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        let shared = computer["about"]["is_shared"].take();
        computer.retain(|name, _| {
            ["id", "name", "is_on", "last_seen_at", "lent_by", "open_to", "used_now"].contains(&name.as_str())
        });
        computer.insert("other_devices_may_use_it".into(), shared);
    }
    all
}

/// The next day and a half by the hour, and the days after that. Of the rest, only what matters now.
fn weather(mut forecast: Value) -> Value {
    let now = jiff::Timestamp::now();
    let is_over = |hour: &Value| {
        let from = hour["from"].as_str().and_then(|from| from.parse::<jiff::Timestamp>().ok());
        from.is_none_or(|from| from + jiff::SignedDuration::from_hours(1) < now)
    };
    fn list<'a>(value: &'a mut Value, name: &str) -> Option<&'a mut Vec<Value>> {
        value.get_mut(name)?.as_array_mut()
    }
    if let Some(hours) = list(&mut forecast, "hours") {
        hours.retain(|hour| !is_over(hour));
        hours.truncate(36);
        for hour in hours.iter_mut().filter_map(Value::as_object_mut) {
            hour.retain(|name, _| {
                ["from", "sky", "temperature", "precipitation", "chance", "wind"].contains(&name.as_str())
            });
        }
    }
    let Some(more) = forecast.get_mut("more") else { return forecast };
    // They change slowly, so now is enough.
    for name in ["air", "sea"] {
        if let Some(hours) = list(more, name) {
            hours.retain(|hour| !is_over(hour));
            hours.truncate(1);
        }
    }
    if let Some(lights) = list(more, "lights") {
        lights.retain(|lights| lights["strength"].as_f64().is_some_and(|strength| strength >= 0.3));
    }
    for day in list(more, "weeks").into_iter().flatten().filter_map(Value::as_object_mut) {
        day.retain(|name, _| ["day", "low", "high", "precipitation", "chance"].contains(&name.as_str()));
    }
    forecast
}

/// The price of each hour, without what it's made of.
fn electricity(answer: Value) -> Value {
    let Ok(Electricity { contract, prices, problem, .. }) = serde_json::from_value(answer.clone()) else {
        return answer;
    };
    let mut hours: BTreeMap<jiff::Timestamp, (f64, f64)> = BTreeMap::new();
    for span in &prices {
        let mut at = span.from;
        while at < span.until {
            let second = at.as_second();
            let hour = jiff::Timestamp::from_second(second - second.rem_euclid(3600)).unwrap_or(at);
            let end = (hour + jiff::SignedDuration::from_hours(1)).min(span.until);
            let time = end.duration_since(at).as_secs_f64();
            let (sum, known) = hours.entry(hour).or_default();
            (*sum, *known) = (*sum + span.price() * time, *known + time);
            at = end;
        }
    }
    let price = |(from, (sum, known)): (_, (f64, f64))| json!([from, (sum / known * 1000.).round() / 1000.]);
    let hours: Vec<Value> = hours.into_iter().map(price).collect();
    json!({ "contract": contract, "hours": hours, "problem": problem })
}

/// Without what only an app needs to draw the photos.
fn posts(mut page: Value) -> Value {
    page["posts"].as_array_mut().into_iter().flatten().for_each(post);
    page
}

/// Just the notes.
fn wall(mut answer: Value) -> Value {
    let mut notes = if answer.is_array() { answer } else { answer["notes"].take() };
    for note in notes.as_array_mut().into_iter().flatten() {
        post(note);
        note["note"].as_object_mut().and_then(|note| note.remove("color"));
    }
    notes
}

fn post(post: &mut Value) {
    for photo in post["photos"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        photo.retain(|name, _| ["id", "taken_at", "video"].contains(&name.as_str()));
    }
}

/// Set once the hub has started, and empty again when it stops.
pub type Held = parking_lot::RwLock<Option<Arc<dyn Hands>>>;

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::*;

    fn given(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn every_deed_is_in_one_tool() {
        for deed in DEEDS {
            let parts = PARTS.iter().filter(|part| part.has(deed)).count();
            assert_eq!(parts, 1, "{} is in {parts} of them", deed.name);
        }
        for part in &PARTS {
            assert!(crate::tools::own(part.tool).is_some(), "the assistant doesn't get {}", part.tool);
            // In characters. Whatever makes one longer is better off in a part of its own.
            let length = part.list().len();
            assert!((1..6_000).contains(&length), "{} has {length}", part.tool);
        }
    }

    /// All that the hub answers, such as `PUT /people/{}/name`, straight from the sources.
    fn answered() -> BTreeSet<String> {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut answered = BTreeSet::new();
        let is_real = |part: &fs::DirEntry| {
            let name = part.file_name().to_string_lossy().into_owned();
            name != "hub-test-home" && !name.starts_with("hub-pretend-")
        };
        for part in fs::read_dir(crates).unwrap().flatten().filter(is_real) {
            let mut folders = vec![part.path().join("src")];
            while let Some(folder) = folders.pop() {
                for path in fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()) {
                    if path.is_dir() {
                        folders.push(path);
                        continue;
                    }
                    let source = fs::read_to_string(&path).unwrap_or_default();
                    // What a test answers by itself, such as in place of a website, is none of it.
                    let source = source
                        .split(
                            "#[cfg(test)]
mod ",
                        )
                        .next()
                        .unwrap_or_default();
                    // Everything about the AI is under one path, which the file itself says.
                    let within = if source.contains(".nest(\"/ai\", ") { "/ai" } else { "" };
                    for call in source.split(".route(").skip(1) {
                        answered
                            .extend(routes(call).into_iter().map(|(method, path)| format!("{method} {within}{path}")));
                    }
                }
            }
        }
        answered
    }

    /// Those of one call, from behind its first parenthesis: `"/people/{id}/name", put(rename).get(name))`.
    fn routes(call: &str) -> Vec<(String, String)> {
        let start = call.trim_start();
        let start = start.strip_prefix("&format!(").unwrap_or(start);
        let Some((path, rest)) = start.strip_prefix('"').and_then(|start| start.split_once('"')) else { return vec![] };
        // The pages for the guests of a meeting and for links are no part of what people do in the app.
        if path.starts_with("{PATH}") || path.starts_with("{PAGE}") {
            return vec![];
        }
        let mut open = 1;
        let mut is_open = |c: char| {
            open += i32::from(c == '(') - i32::from(c == ')');
            open > 0
        };
        let rest: String = rest.strip_prefix(')').unwrap_or(rest).chars().take_while(|c| is_open(*c)).collect();
        // What people say about something is answered in the same way for each of these.
        let paths = match path.strip_prefix("{things}") {
            Some(path) => ["/posts", "/files"].map(|things| format!("{things}{path}")).into(),
            None => vec![path.to_owned()],
        };
        let has = |method: &&str| {
            rest.match_indices(&format!("{method}("))
                .any(|(at, _)| !rest[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
        };
        let methods = ["get", "post", "put", "patch", "delete", "any"].into_iter().filter(has);
        methods.flat_map(|method| paths.iter().map(|path| (method.to_uppercase(), plain(path)))).collect()
    }

    /// Without the names of what goes into a path, and without what is asked.
    fn plain(path: &str) -> String {
        let path = path.split('?').next().unwrap_or_default().replace("{{", "{").replace("}}", "}");
        let parts = path.split('/').map(|part| if part.starts_with('{') { "{}" } else { part });
        parts.collect::<Vec<_>>().join("/")
    }

    #[test]
    fn it_can_do_everything_that_people_can() {
        let mut known: BTreeSet<String> =
            DEEDS.iter().map(|deed| format!("{} {}", deed.method, plain(deed.path))).collect();
        for line in include_str!("deeds/left_out.txt").lines() {
            if let Some(tool) = line.strip_prefix("# With the tool ") {
                assert!(crate::tools::own(tool).is_some(), "there is no tool {tool} any more");
            }
            let Some((methods, path)) = line.split_once(" /") else { continue };
            for method in methods.split(',') {
                let route = format!("{method} {}", plain(&format!("/{path}")));
                assert!(known.insert(route.clone()), "{route} is a deed already, or in the list twice");
            }
        }
        let answered = answered();
        let gone: Vec<_> = known.difference(&answered).collect();
        assert!(gone.is_empty(), "the hub does not answer these any more: {gone:#?}");
        let missing: Vec<_> = answered.difference(&known).collect();
        assert!(
            missing.is_empty(),
            "How does the AI do this? Add a deed for it, or say in deeds/left_out.txt which tool does it or why nothing \
             does: {missing:#?}"
        );
    }

    #[test]
    fn the_colors_of_the_app_are_known() {
        let add = find("calendars.add").unwrap();
        for color in hub_protocol::colors::COLORS {
            assert!(add.input.contains(color), "{color} is missing");
        }
    }

    #[test]
    fn only_what_is_written_down_counts() {
        let names = |name| given_names(find(name).unwrap().input).collect::<Vec<_>>();
        assert_eq!(names("to_dos.add"), ["list", "name", "due", "notes", "who", "source"]);
        assert_eq!(names("calendars.add"), ["audience", "name", "description", "color", "icon", "content"]);
        assert_eq!(names("calendars.change"), ["id", "version"]);
        assert_eq!(names("people.birthday"), ["id", "body"]);
        let check = |name, input| find(name).unwrap().check(&given(input));
        assert!(check("calendars.add", json!({ "audience": "private", "name": "Trips" })).is_ok());
        assert!(check("people.birthday", json!({ "id": Uuid::nil(), "body": null })).is_ok());
        // It would be kept in the list, for whoever sees that.
        assert!(check("to_dos.add", json!({ "list": Uuid::nil(), "audience": "private" })).is_err());
        assert!(check("calendars.add", json!({ "audience": "private", "body": { "audience": "home" } })).is_err());
        let adds = |input| find("to_dos.add").unwrap().only_adds(&given(input));
        assert!(adds(json!({ "list": Uuid::nil(), "name": "Pay" })));
        assert!(!adds(json!({ "list": Uuid::nil(), "name": "Pay", "instead_of": Uuid::nil() })));
        // Whoever sees something can only be known if it is among what to give.
        for deed in DEEDS {
            let names: Vec<_> = given_names(deed.input).collect();
            let of_the_path =
                deed.path.split(['/', '?', '&']).filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'));
            for name in of_the_path.map(|name| name.trim_end_matches(":word")) {
                assert!(names.contains(&name), "{} does not say that it takes {name}: {names:?}", deed.name);
            }
        }
    }

    #[test]
    fn nobody_in_a_browser_lets_somebody_in() {
        let (lasting, others): (Vec<_>, Vec<_>) = DEEDS
            .iter()
            .filter(|deed| hub_web::is_lasting(deed.method, &format!("/v1{}", deed.path)))
            .partition(|deed| deed.is_lasting());
        let names = |deeds: Vec<&Deed>| deeds.iter().map(|deed| deed.name).collect::<Vec<_>>();
        let lasting = names(lasting);
        for name in ["people.invite", "homes.connect", "share.create_link", "apps.change", "hub.switch_from_anywhere"] {
            assert!(lasting.contains(&name), "{name}");
        }
        // They let nobody in. The hub keeps notices about sign-ins from the assistant.
        let harmless = ["notices.want", "plugins.pause", "connectors.refresh", "homes.show_received"];
        assert_eq!(names(others), harmless);
    }

    #[test]
    fn somebody_thought_about_all_that_a_browser_can_change() {
        let (mut areas, mut fine) = (BTreeSet::new(), BTreeSet::new());
        for line in include_str!("deeds/in_browsers.txt").lines() {
            if let Some((methods, path)) = line.split_once(" /").filter(|_| !line.starts_with('#')) {
                fine.extend(methods.split(',').map(|method| format!("{method} {}", plain(&format!("/{path}")))));
            } else if line.starts_with('/') {
                areas.insert(line);
            }
        }
        let area = |path: &str| path.split('/').nth(1).map(|area| format!("/{area}")).unwrap_or_default();
        let changes: BTreeSet<_> = answered().into_iter().filter(|route| !route.starts_with("GET ")).collect();
        let is_lasting = |route: &str| {
            route.split_once(' ').is_some_and(|(method, path)| hub_web::is_lasting(method, &format!("/v1{path}")))
        };
        let in_areas = |route: &&String| areas.contains(area(route).as_str());
        let twice: Vec<_> = changes.iter().filter(|route| is_lasting(route) && fine.contains(*route)).collect();
        assert!(twice.is_empty(), "these are in `is_lasting` already: {twice:#?}");
        let refused: Vec<_> = changes.iter().filter(in_areas).filter(|route| is_lasting(route)).collect();
        assert!(refused.is_empty(), "some of this area is in `is_lasting`, so list the rest one by one: {refused:#?}");
        let gone: Vec<_> = fine.difference(&changes).collect();
        assert!(gone.is_empty(), "the hub does not answer these any more: {gone:#?}");
        let open: Vec<_> = changes.difference(&fine).filter(|route| !is_lasting(route) && !in_areas(route)).collect();
        assert!(open.is_empty(), "may somebody do this in a browser? Read in_browsers.txt: {open:#?}");
    }

    #[test]
    fn requests_are_put_together() {
        let id = Uuid::from_u128(7);
        let made = find("people.rename").unwrap().request(given(json!({ "id": id, "name": "Leo" })), "UTC").unwrap();
        assert_eq!((made.method, made.path), ("PUT", format!("/people/{id}/name")));
        assert_eq!(made.body, Some(json!({ "name": "Leo" })));
        let made = find("people.birthday").unwrap().request(given(json!({ "id": id, "body": null })), "UTC").unwrap();
        assert_eq!(made.body, Some(Value::Null));
        let made = find("places.find").unwrap().request(given(json!({ "search": "Åsgata 1" })), "UTC").unwrap();
        assert_eq!((made.path.as_str(), made.body), ("/locations?search=%C3%85sgata%201", None));
        let made = find("calendars.find").unwrap().request(given(json!({ "text": "x" })), "Europe/Oslo").unwrap();
        assert_eq!(made.path, "/calendar/find?time_zone=Europe%2FOslo");
        let share = json!({ "area": "files", "item": id, "home": id, "access": "read" });
        let made = find("homes.share").unwrap().request(given(share), "UTC").unwrap();
        assert_eq!(made.path, format!("/shares/files/{id}/homes/{id}"));
        assert_eq!(made.body, Some(json!({ "access": "read" })));
        // Nothing but an id or a word gets into the path.
        let wrong = find("homes.shared_with").unwrap().request(given(json!({ "area": "../x", "item": id })), "UTC");
        assert!(wrong.unwrap_err().contains("needs area"));
        let wrong = find("people.remove").unwrap().request(given(json!({ "id": "../devices" })), "UTC");
        assert!(wrong.unwrap_err().contains("needs id"));
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = DEEDS.iter().map(|deed| deed.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), DEEDS.len());
    }
}
