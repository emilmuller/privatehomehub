//! Where a conversation works that has no folder from its project: in a folder of its own, on one of the person's
//! computers. It gets that when it needs one for the first time, so nobody has to think of it. They can choose another
//! folder at any time, on any of their computers.

use std::sync::Arc;

use hub_protocol::ai::{
    Computer, Freedom,
    computer::Surroundings,
    computers::{Ask, KnownComputer},
};
use uuid::Uuid;

use crate::{account::Account, books::Talk, computers::NotDone, finds::CONVERSATIONS, folder};

impl Account {
    /// Gives a conversation a folder of its own, on that computer if one is named. Otherwise it is the one that somebody
    /// writes on, or one that all of their devices may use.
    pub async fn give_folder(self: &Arc<Self>, talk: &Talk, on: Option<Uuid>) -> Result<Computer, NotDone> {
        // Helpers begin at the same moment, and share the folder of whoever has sent them.
        let _turn = self.computers.giving.lock().await;
        let first = self.first_of(talk).await?;
        let computer = match first.shown.computer.clone() {
            Some(computer) if on.is_none_or(|on| on == computer.device_id) => computer,
            _ => self.new_folder(&first, on).await?,
        };
        // One that goes to another computer goes alone.
        if on.is_none() && first.shown.id != talk.shown.id && first.shown.computer.is_none() {
            self.work_there(first.shown.id, Some(&computer)).await?;
        }
        self.work_there(talk.shown.id, Some(&computer)).await?;
        Ok(computer)
    }

    /// The conversation that this one is a part of.
    async fn first_of(&self, talk: &Talk) -> Result<Talk, NotDone> {
        let mut first = self.books.talk(talk.shown.id).await.map_err(anyhow::Error::from)?.unwrap_or(talk.clone());
        while let Some(parent) = first.shown.parent {
            match self.books.talk(parent).await.map_err(anyhow::Error::from)? {
                // What lies in the folder of a project is not for whatever else somebody needs on the way.
                Some(parent) if !parent.is_in_a_folder => first = parent,
                _ => break,
            }
        }
        Ok(first)
    }

    async fn new_folder(&self, talk: &Talk, on: Option<Uuid>) -> Result<Computer, NotDone> {
        let known = self.known_computers().await?;
        let is_from_here = |computer: &KnownComputer| talk.written_on == Some(computer.id);
        let mut usable: Vec<_> =
            known.iter().filter(|computer| can_be_used(computer, is_from_here(computer))).collect();
        usable.sort_by_key(|computer| !is_from_here(computer));
        if let Some(on) = on {
            // It says itself what is wrong with it.
            usable = known.iter().filter(|computer| computer.id == on).collect();
        }
        let mut trouble = None;
        for computer in usable {
            let ask = Ask::OwnFolder {
                conversation: talk.shown.id,
                name: talk.shown.title.clone(),
                is_from_here: is_from_here(computer),
            };
            match self.ask_computer(computer.id, ask).await {
                Ok(folder) => {
                    return Ok(Computer {
                        device_id: computer.id,
                        name: computer.name.clone(),
                        folder: serde_json::from_value(folder).map_err(anyhow::Error::from)?,
                        platform: computer.platform.clone(),
                        freedom: Freedom::Files,
                        is_own: true,
                    });
                }
                Err(error) => trouble = Some(error),
            }
        }
        Err(trouble.unwrap_or_else(|| NotDone::NoneIsReady(what_is_missing(&known))))
    }

    /// From now on a conversation works somewhere else, or nowhere until it needs a folder again.
    pub async fn work_there(self: &Arc<Self>, id: Uuid, computer: Option<&Computer>) -> anyhow::Result<()> {
        let talk = self.books.set_workspace(id, computer).await?;
        if let Some(computer) = computer {
            self.books.move_work_to(id, computer.device_id).await?;
        }
        self.changed(CONVERSATIONS, id);
        self.show(talk.shown);
        // What waits for a yes may be allowed now.
        self.nudge(id);
        Ok(())
    }

    /// Everything about the place where a conversation works that the AI should know before it begins there.
    pub async fn workplace(&self, talk: &Talk, computer: &Computer) -> anyhow::Result<Vec<(String, String)>> {
        let mut shown = talk.shown.clone();
        shown.computer = Some(computer.clone());
        Ok(topics(computer, self.look_around(&shown).await.as_ref(), &self.known_computers().await?))
    }

    /// Whether Python can run on a computer in a way that it only reaches the folder it works in.
    pub async fn has_sandbox(&self, computer: Uuid) -> sqlx::Result<bool> {
        let query = "select coalesce((about->>'has_sandbox')::boolean, false) from computers where device_id = $1";
        let has: Option<bool> = sqlx::query_scalar(query).bind(computer).fetch_optional(&self.books.pool).await?;
        Ok(has.unwrap_or(false))
    }
}

fn can_be_used(computer: &KnownComputer, is_from_here: bool) -> bool {
    computer.is_on && computer.about.is_for_every_chat && (is_from_here || computer.about.is_shared)
}

/// Why there is no computer to work on, for the AI, which tells the person what helps.
fn what_is_missing(known: &[KnownComputer]) -> String {
    let named = |computers: Vec<&KnownComputer>| {
        computers.iter().map(|computer| format!("“{}”", computer.name)).collect::<Vec<_>>().join(", ")
    };
    let (on, off): (Vec<_>, Vec<_>) = known.iter().partition(|computer| computer.is_on);
    let mut text = "This needs a computer of the person, and none is ready.".to_owned();
    if known.is_empty() {
        text += " It works as soon as they open the hub's app on a computer and sign in there.";
    }
    if !off.is_empty() {
        text += &format!(" Off, or the hub's app isn't open there: {}. It works as soon as it is.", named(off));
    }
    if !on.is_empty() {
        let on = named(on);
        text += &format!(" On, but not allowed for this chat: {on}. It can be allowed there, in Settings > Computers.");
    }
    text + " Tell the person what they can do, and that you go on then."
}

/// What it should have in mind about the place where it works.
pub fn topics(computer: &Computer, around: Option<&Surroundings>, known: &[KnownComputer]) -> Vec<(String, String)> {
    let whose = match computer.is_own {
        true => "a folder that was made for this conversation",
        false => "a folder that the person has chosen",
    };
    let mut place = format!("You work in {} on “{}”, {whose}.", computer.folder, computer.name);
    if around.is_none() {
        place += " That computer doesn't answer at the moment. What you ask it for is done when it is back.";
    }
    let mut topics = vec![("Where you work".to_owned(), place)];
    topics.extend(folder::topics(computer, around));
    let others = known.iter().filter(|other| other.id != computer.device_id).map(|other| {
        let on = if other.is_on { "on" } else { "off" };
        let has = std::iter::once(&other.about.system).chain(&other.about.programs).filter(|one| !one.is_empty());
        format!("- “{}” ({on}): {}", other.name, has.map(String::as_str).collect::<Vec<_>>().join(", "))
    });
    let others = others.collect::<Vec<_>>().join("\n");
    if !others.is_empty() {
        topics.push(("Other computers of this person".into(), others));
    }
    topics
}
